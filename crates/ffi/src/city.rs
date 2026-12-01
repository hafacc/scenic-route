//! One city's router, opened from the files the app has stored.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use scenic_core as engine;
use scenic_core::{
    CityConfig, CityFeeds, DecodeError, FerrySchedule, Graph, GraphIdentity, PollenFeed,
    PollenIndex, PollenInputs, PollenTable, Router, ShadeBins, ShadeInputs, ShedHistory, SnapIndex,
    TransitSchedule,
};

use crate::error::ScenicError;
use crate::records::{
    DragEnd, DragRequest, LatLng, LocalClock, PlanReply, RouteReply, RouteRequest, RouteStep,
    SnapPair, WaypointPlan, Weights,
};

// The pollen rows are one file per slot of the year.
const POLLEN_SLOTS: usize = 12;

/// Where a city's pollen inputs are on disk.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PollenFiles {
    /// The city's id in the tree-cover manifest.
    pub city: String,
    /// The tree-cover manifest, which holds the city's pollen table.
    pub manifest: String,
    /// `routing/pollen/<city>/index.json`.
    pub index: String,
    /// The folder of `<slot>.bin.gz` row files; a missing slot carries nothing.
    pub rows: String,
    /// `pollen/<city>.json`, this year's dates, when the app has it.
    pub feed: Option<String>,
}

/// Where a city's files are on disk, and what the core needs to know about the city beyond them.
///
/// A feed left out routes as the web does when that file can't be read.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CityFiles {
    /// `routing/<city>.bin`.
    pub graph: String,
    /// The graph's hash, from `routing/<city>.version.json`.
    pub graph_hash: String,
    /// The graph's durable key space hash, from the same file.
    pub key_hash: String,
    /// Where the sun is seen from.
    pub center: LatLng,
    /// Trees keep their leaves all year, for rain as for shade.
    pub evergreen: bool,
    /// The city's cap on a pier wait, when it sets one.
    pub max_ferry_wait_seconds: Option<f64>,
    /// The city's cap on a platform wait, when it sets one.
    pub max_transit_wait_seconds: Option<f64>,
    /// `transit-schedule/<city>.bin`.
    pub transit_schedule: Option<String>,
    /// `ferry-schedule/<city>.bin`.
    pub ferry_schedule: Option<String>,
    /// `sheds/<city>/sheds.tsv`, for a city that has scaffolding.
    pub sheds: Option<String>,
    /// The folder `routing/shade/<city>/`, holding `bins.json` and one `<index>.bin` per bin.
    pub shade: Option<String>,
    /// The pollen inputs, for a city with the pollen layer.
    pub pollen: Option<PollenFiles>,
}

fn read(path: &Path) -> Result<Vec<u8>, ScenicError> {
    fs::read(path).map_err(|error| ScenicError::Read {
        path: path.display().to_string(),
        reason: error.to_string(),
    })
}

fn read_pollen(files: &PollenFiles) -> Result<Option<PollenInputs>, ScenicError> {
    let Some(table) = PollenTable::from_manifest(&read(Path::new(&files.manifest))?, &files.city)?
    else {
        return Ok(None);
    };
    let index = PollenIndex::parse(&read(Path::new(&files.index))?)?;
    let folder = Path::new(&files.rows);
    let mut rows = BTreeMap::new();
    for slot in 0..POLLEN_SLOTS {
        let path = folder.join(format!("{slot}.bin.gz"));
        if path.exists() {
            rows.insert(slot, engine::gunzip(&read(&path)?)?);
        }
    }
    let feed = match &files.feed {
        Some(path) => PollenFeed::parse(&read(Path::new(path))?),
        None => None,
    };
    Ok(Some(PollenInputs {
        table,
        feed,
        index,
        rows,
    }))
}

fn read_shade(folder: &str) -> Result<ShadeInputs, ScenicError> {
    let folder = PathBuf::from(folder);
    let bins = ShadeBins::parse(&read(&folder.join("bins.json"))?)?;
    Ok(ShadeInputs {
        bins,
        load: Box::new(move |index| {
            fs::read(folder.join(format!("{index}.bin")))
                .map_err(|error| DecodeError::Invalid(format!("shade bin {index}: {error}")))
        }),
    })
}

fn read_feeds(files: &CityFiles) -> Result<CityFeeds, ScenicError> {
    let transit = match &files.transit_schedule {
        Some(path) => Some(TransitSchedule::from_bytes(&read(Path::new(path))?, None)?),
        None => None,
    };
    let ferries = match &files.ferry_schedule {
        Some(path) => Some(FerrySchedule::from_bytes(&read(Path::new(path))?, None)?),
        None => None,
    };
    let sheds = match &files.sheds {
        Some(path) => Some(ShedHistory::parse(&String::from_utf8_lossy(&read(
            Path::new(path),
        )?))?),
        None => None,
    };
    let shade = files.shade.as_deref().map(read_shade).transpose()?;
    let pollen = match &files.pollen {
        Some(pollen) => read_pollen(pollen)?,
        None => None,
    };
    Ok(CityFeeds {
        shade,
        transit,
        ferries,
        sheds,
        pollen,
    })
}

/// One city's router: its graph, feeds and the search state carried between requests.
///
/// Each request prepares the departure's fields first, as the web's worker does, so one call
/// answers one request. Calls block for as long as the search takes; make them off the main
/// thread.
#[derive(uniffi::Object)]
pub struct CityRouter {
    router: Mutex<Router>,
    index: SnapIndex,
}

impl CityRouter {
    fn router(&self) -> MutexGuard<'_, Router> {
        // A panic mid-request leaves only caches behind, which every request rebuilds as needed.
        self.router.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // An edge from another graph (one loaded before a data update) would index past this one's columns.
    fn check_edges(&self, edges: impl IntoIterator<Item = u32>) -> Result<(), ScenicError> {
        let edge_count = self.edge_count();
        match edges.into_iter().find(|&edge| edge >= edge_count) {
            Some(edge) => Err(ScenicError::StaleEdge { edge, edge_count }),
            None => Ok(()),
        }
    }
}

#[uniffi::export]
impl CityRouter {
    /// Reads and decodes a city's graph and feeds.
    #[uniffi::constructor]
    pub fn new(files: CityFiles) -> Result<Self, ScenicError> {
        let identity = GraphIdentity {
            hash: files.graph_hash.clone(),
            key_hash: files.key_hash.clone(),
        };
        let graph = Graph::decode(read(Path::new(&files.graph))?, identity)?;
        let config = CityConfig {
            center: (files.center.lat, files.center.lng),
            evergreen: files.evergreen,
            max_ferry_wait_seconds: files.max_ferry_wait_seconds,
            max_transit_wait_seconds: files.max_transit_wait_seconds,
        };
        let feeds = read_feeds(&files)?;
        let index = SnapIndex::build(&graph);
        Ok(Self {
            router: Mutex::new(Router::new(graph, config, feeds)),
            index,
        })
    }

    /// The graph's edge count.
    pub fn edge_count(&self) -> u32 {
        self.router().graph().edge_count() as u32
    }

    /// Snaps a trip's two ends onto walking edges in one connected component.
    pub fn snap(&self, start: LatLng, dest: LatLng) -> Result<SnapPair, ScenicError> {
        let router = self.router();
        let (start, dest) = self
            .index
            .snap_pair(router.graph(), start.into(), dest.into())?;
        Ok(SnapPair {
            start: start.into(),
            dest: dest.into(),
        })
    }

    /// Plans the route cards for a trip, as the worker's "plan" message, without a wind lean.
    pub fn plan(&self, request: RouteRequest) -> Result<PlanReply, ScenicError> {
        self.check_edges([request.start.edge, request.dest.edge])?;
        Ok(self
            .router()
            .plan(
                &request.start.into(),
                &request.dest.into(),
                &request.clock.into(),
                &request.weights.into(),
                None,
            )
            .into())
    }

    /// Answers a route request through the slider cache, as the worker's "route" message.
    pub fn route(&self, request: RouteRequest) -> Result<RouteReply, ScenicError> {
        self.check_edges([request.start.edge, request.dest.edge])?;
        Ok(self
            .router()
            .answer_route(&engine::RouteRequest {
                clock: request.clock.into(),
                weights: request.weights.into(),
                start: request.start.into(),
                dest: request.dest.into(),
            })
            .into())
    }

    /// Begins a drag of one end; the first move builds the drag's solver.
    pub fn drag_start(&self, which: DragEnd) {
        self.router().drag_start(which.into());
    }

    /// Answers one drag frame, as the worker's "drag:move" message; call `drag_start` first.
    pub fn drag_move(&self, request: DragRequest) -> Result<RouteReply, ScenicError> {
        self.check_edges([request.anchor.edge, request.moving.edge])?;
        Ok(self
            .router()
            .answer_drag(&engine::DragRequest {
                clock: request.clock.into(),
                weights: request.weights.into(),
                anchor: request.anchor.into(),
                moving: request.moving.into(),
                anchor_seconds: request.anchor_seconds,
            })
            .into())
    }

    /// Ends a drag, dropping its solver.
    pub fn drag_end(&self) {
        self.router().drag_end();
    }

    /// The Google Maps pins along a route's steps, as the worker's "waypoints" message.
    pub fn waypoints(
        &self,
        clock: LocalClock,
        weights: Weights,
        steps: Vec<RouteStep>,
    ) -> Result<WaypointPlan, ScenicError> {
        self.check_edges(steps.iter().map(|step| step.edge))?;
        let steps: Vec<engine::RouteStep> = steps.into_iter().map(Into::into).collect();
        Ok(self
            .router()
            .answer_waypoints(&clock.into(), &weights.into(), &steps)
            .into())
    }
}
