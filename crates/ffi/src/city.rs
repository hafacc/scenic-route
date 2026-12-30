//! One city's router, opened from the files the app has stored.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use scenic_core as engine;
use scenic_core::lens::{Available, effective_weights, graph_factors, lens_by_id};
use scenic_core::{
    CityConfig, CityFeeds, DecodeError, Factor, FamiliarField, FerrySchedule, Graph, GraphIdentity,
    PoiKind, PoiSet, PollenFeed, PollenIndex, PollenInputs, PollenTable, RouteResult, Router,
    ShadeBins, ShadeInputs, ShedHistory, SnapIndex, Subway, TransitSchedule, WindRequest,
};

use crate::error::{ScenicError, TripEnd};
use crate::overlays::clock::local_clock;
use crate::overlays::{Overlays, RegionInfo};
use crate::records::{
    DragEnd, DragRequest, LatLng, LocalClock, PlanReply, RouteReply, RouteRequest, RouteStep,
    SnapPair, WaypointPlan, Weights,
};
use crate::store::{ProgressListener, Store};
use crate::trip::{Extras, PlanListener, Trip, TripRequest, preview_of};
use crate::walks::{Walks, now_ms};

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
    graph: Arc<Graph>,
    index: SnapIndex,
    // Bumped by every plan_trip and cancel_plans; a plan whose ticket is behind is overtaken.
    ticket: AtomicU64,
    opened: Option<Opened>,
    walks: Mutex<RouterWalks>,
}

/// The walks familiarity is read from, and the version of their streets the router's field was
/// built at.
#[derive(Default)]
struct RouterWalks {
    walks: Option<Arc<Walks>>,
    built: Option<u64>,
}

/// What a router opened over the store reads its inputs from, and which it has read.
struct Opened {
    store: Arc<Store>,
    overlays: Arc<Overlays>,
    region: RegionInfo,
    factors: Available,
    inputs: Mutex<Inputs>,
    extras: Mutex<Option<Arc<Extras>>>,
}

/// Which feeds are in the router; one that failed is tried again on the next plan, as the web does.
#[derive(Default)]
struct Inputs {
    // The store's feed pointer count they were read under; a newer pointer reads them again.
    feeds_version: u64,
    shade: bool,
    sheds: bool,
    pollen: bool,
    transit: Schedule,
    ferries: Schedule,
}

/// The installed timetable's `<id>.bin`, whether it is the copy the feed pointer names, and whether
/// its `-past.bin` was read.
#[derive(Default)]
struct Schedule {
    current: Option<Vec<u8>>,
    read: bool,
    past_read: bool,
}

#[derive(Clone, Copy)]
enum Timetable {
    Transit,
    Ferries,
}

impl Timetable {
    fn folder(self) -> &'static str {
        match self {
            Self::Transit => "transit-schedule",
            Self::Ferries => "ferry-schedule",
        }
    }

    fn needs_past(self, router: &Router, clock: &engine::LocalClock) -> bool {
        let feeds = router.feeds();
        match self {
            Self::Transit => feeds
                .transit
                .as_ref()
                .is_some_and(|schedule| schedule.needs_past(clock)),
            Self::Ferries => feeds
                .ferries
                .as_ref()
                .is_some_and(|schedule| schedule.needs_past(clock)),
        }
    }

    /// Parses and installs the timetable; one that won't parse leaves the installed one in place.
    fn install(self, router: &mut Router, current: &[u8], past: Option<&[u8]>) -> bool {
        let installed = match self {
            Self::Transit => TransitSchedule::from_bytes(current, past)
                .map(|schedule| router.set_transit(Some(schedule))),
            Self::Ferries => FerrySchedule::from_bytes(current, past)
                .map(|schedule| router.set_ferries(Some(schedule))),
        };
        installed
            .inspect_err(|error| eprintln!("{} unreadable: {error}", self.folder()))
            .is_ok()
    }
}

const POLLEN_ROWS: &str = "routing/pollen";

// A failed read leaves the input off, as the web's catch blocks do.
fn best_effort(store: &Store, path: String) -> Option<Vec<u8>> {
    store.read(path).ok().flatten()
}

fn inside(region: &RegionInfo, point: LatLng) -> bool {
    let bounds = region.bounds;
    (bounds.south..=bounds.north).contains(&point.lat)
        && (bounds.west..=bounds.east).contains(&point.lng)
}

impl Opened {
    fn path(&self, folder: &str, file: &str) -> String {
        format!("{folder}/{}{file}", self.region.id)
    }

    fn offers(&self, overlay: &str) -> bool {
        self.region
            .overlays
            .iter()
            .any(|offered| offered == overlay)
    }

    /// What the departure and weights read that the router lacks (`CoreCity.ready`); false when
    /// `overtaken` said so between two reads, each of which may wait on the network.
    fn ready(
        &self,
        router: &mut Router,
        clock: &engine::LocalClock,
        weights: &engine::Weights,
        pollen_off: &[String],
        overtaken: &dyn Fn() -> bool,
    ) -> bool {
        let mut guard = self.inputs.lock().unwrap_or_else(PoisonError::into_inner);
        let inputs = &mut *guard;
        let region = &self.region.id;
        let feeds_version = self.store.feeds_version();
        if inputs.feeds_version != feeds_version {
            // The new pointer may name none of a feed, so the old one goes before the reads; a
            // timetable stays until its successor has been read, so a failed refresh plans on it.
            router.set_sheds(None);
            router.set_pollen(None);
            let stale = |schedule: &mut Schedule| Schedule {
                current: schedule.current.take(),
                read: false,
                past_read: false,
            };
            *inputs = Inputs {
                feeds_version,
                shade: inputs.shade,
                transit: stale(&mut inputs.transit),
                ferries: stale(&mut inputs.ferries),
                ..Inputs::default()
            };
        }
        if overtaken() {
            return false;
        }
        if weights.shade != 0.0 && !inputs.shade {
            let bins = self.store.read(format!("routing/shade/{region}/bins.json"));
            if let Ok(bins) = bins {
                inputs.shade = true;
                let shade = bins
                    .and_then(|bytes| ShadeBins::parse(&bytes).ok())
                    .map(|bins| {
                        let store = Arc::clone(&self.store);
                        let folder = format!("routing/shade/{region}");
                        ShadeInputs {
                            bins,
                            load: Box::new(move |index| {
                                match store.read(format!("{folder}/{index}.bin")) {
                                    Ok(Some(bytes)) => Ok(bytes),
                                    Ok(None) => {
                                        Err(DecodeError::Invalid(format!("no shade bin {index}")))
                                    }
                                    Err(error) => Err(DecodeError::Invalid(error.to_string())),
                                }
                            }),
                        }
                    });
                router.set_shade(shade);
            }
        }
        let reads_sheds = weights.shade != 0.0 || weights.shelter != 0.0 || !weights.allow_sheds;
        if overtaken() {
            return false;
        }
        if reads_sheds && self.offers("scaffolding") && !inputs.sheds {
            let history = best_effort(&self.store, format!("sheds/{region}/sheds.tsv"))
                .and_then(|bytes| ShedHistory::parse(&String::from_utf8_lossy(&bytes)).ok());
            if let Some(history) = history {
                inputs.sheds = true;
                router.set_sheds(Some(history));
            }
        }
        for (kind, allowed, schedule) in [
            (
                Timetable::Ferries,
                weights.allow_ferries,
                &mut inputs.ferries,
            ),
            (
                Timetable::Transit,
                weights.allow_transit,
                &mut inputs.transit,
            ),
        ] {
            if !allowed {
                continue;
            }
            if overtaken() {
                return false;
            }
            if !schedule.read {
                self.read_timetable(router, kind, schedule);
            }
            if overtaken() {
                return false;
            }
            // Only a day before the standing timetable took effect pays for the history file.
            if let Some(current) = &schedule.current
                && schedule.read
                && !schedule.past_read
                && kind.needs_past(router, clock)
                && let Ok(past) = self.store.read(self.path(kind.folder(), "-past.bin"))
            {
                schedule.past_read = true;
                kind.install(router, current, past.as_deref());
            }
        }
        if overtaken() {
            return false;
        }
        if weights.pollen != 0.0 && self.offers("pollen") {
            if !inputs.pollen {
                let table = self.overlays.pollen_table(region).ok().flatten();
                let index = best_effort(&self.store, format!("{POLLEN_ROWS}/{region}/index.json"))
                    .and_then(|bytes| PollenIndex::parse(&bytes).ok());
                if let (Some(table), Some(index)) = (table, index) {
                    inputs.pollen = true;
                    let feed: Option<PollenFeed> = self.overlays.pollen_feed(region).ok().flatten();
                    router.set_pollen(Some(PollenInputs {
                        table,
                        feed,
                        index,
                        rows: BTreeMap::new(),
                    }));
                }
            }
            router.set_pollen_off(pollen_off.iter().cloned().collect::<BTreeSet<_>>());
            for slot in router.missing_pollen_rows(clock) {
                if overtaken() {
                    return false;
                }
                let row = best_effort(&self.store, format!("{POLLEN_ROWS}/{region}/{slot}.bin.gz"))
                    .and_then(|bytes| engine::gunzip(&bytes).ok());
                if let Some(row) = row {
                    router.add_pollen_row(slot, row);
                }
            }
        }
        true
    }

    /// Reads the timetable the feed pointer names and installs it. One that is missing, fails to
    /// download or won't parse leaves the installed one in place and is read again on the next
    /// plan; so is an older copy the store served because the named one failed to download.
    fn read_timetable(&self, router: &mut Router, kind: Timetable, schedule: &mut Schedule) {
        let path = self.path(kind.folder(), ".bin");
        match self.store.read(path.clone()) {
            Ok(Some(bytes)) => {
                let unchanged = schedule.current.as_ref() == Some(&bytes);
                if unchanged || kind.install(router, &bytes, None) {
                    if !unchanged {
                        schedule.current = Some(bytes);
                        schedule.past_read = false;
                    }
                    if self.store.has(path.clone()) {
                        schedule.read = true;
                        self.store.settle_feed(&path);
                    }
                } else {
                    // Fetched again on the next plan, in case the copy on disk is what is broken.
                    self.store.discard_feed(&path);
                }
            }
            Ok(None) => {}
            Err(error) => eprintln!("{} unavailable: {error}", kind.folder()),
        }
    }

    /// The subway tracks (where the graph rides) and the landmarks and art, kept once every read
    /// has answered; a part whose read failed is left out and read again on the next plan.
    fn extras(&self, graph: &Graph) -> Arc<Extras> {
        let kept = self
            .extras
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(extras) = kept {
            extras
        } else {
            let region = &self.region.id;
            let mut answered = true;
            let mut read = |path: String| {
                self.store.read(path).unwrap_or_else(|_| {
                    answered = false;
                    None
                })
            };
            let tracks = if graph.board_edges().is_empty() {
                None
            } else {
                read(format!("subway/{region}.bin")).and_then(|bytes| Subway::decode(&bytes).ok())
            };
            let landmarks = read(format!("landmarks/{region}.bin"))
                .and_then(|bytes| PoiSet::decode(&bytes, PoiKind::Landmark.magic()).ok());
            let art = read(format!("art/{region}.bin"))
                .and_then(|bytes| PoiSet::decode(&bytes, PoiKind::Art.magic()).ok());
            let extras = Arc::new(Extras {
                tracks,
                landmarks,
                art,
            });
            if answered {
                *self.extras.lock().unwrap_or_else(PoisonError::into_inner) =
                    Some(Arc::clone(&extras));
            }
            extras
        }
    }
}

impl CityRouter {
    fn over(router: Router, opened: Option<Opened>) -> Self {
        let graph = router.shared_graph();
        Self {
            index: SnapIndex::build(&graph),
            graph,
            router: Mutex::new(router),
            ticket: AtomicU64::new(0),
            opened,
            walks: Mutex::new(RouterWalks::default()),
        }
    }

    fn walks(&self) -> MutexGuard<'_, RouterWalks> {
        self.walks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the region answers: what the graph carries, pollen where the region has the layer,
    /// and familiar where walks are set and some street here reads as familiar.
    fn available(&self) -> Available {
        let mut factors = match &self.opened {
            Some(opened) => opened.factors.clone(),
            None => graph_factors(&self.graph),
        };
        if let Some(opened) = &self.opened
            && let Some(walks) = &self.walks().walks
            && walks.here(opened.region.id.clone(), now_ms() as i64)
        {
            factors.insert(Factor::Familiar);
        }
        factors
    }

    /// Brings the router's familiarity up to the walks' streets (`map-shell.svelte` hands the web
    /// worker a new field whenever the walks change).
    fn sync_familiar(&self, router: &mut Router, region: &str) {
        let mut state = self.walks();
        let Some(walks) = state.walks.clone() else {
            return;
        };
        let version = walks.version();
        if state.built != Some(version) {
            let field = FamiliarField::build(&self.graph, &walks.records(region), now_ms());
            router.set_familiar(field);
            state.built = Some(version);
        }
    }

    /// The Google Maps pins for a route's steps.
    pub(crate) fn waypoints_for(
        &self,
        clock: &engine::LocalClock,
        weights: &engine::Weights,
        steps: &[engine::RouteStep],
    ) -> engine::WaypointPlan {
        self.router().answer_waypoints(clock, weights, steps)
    }

    /// `plan_trip` with each end's position along its edge set to `meters_from_a`, as a golden
    /// recorded it from the web's own snap.
    #[cfg(test)]
    pub(crate) fn plan_trip_at(
        self: Arc<Self>,
        request: TripRequest,
        meters_from_a: (f64, f64),
    ) -> Result<Arc<Trip>, ScenicError> {
        let ticket = self.ticket.fetch_add(1, Ordering::SeqCst) + 1;
        let (mut start, mut dest) =
            self.index
                .snap_pair(&self.graph, request.start.into(), request.dest.into())?;
        (start.meters_from_a, dest.meters_from_a) = meters_from_a;
        self.plan_snapped(ticket, request, (start, dest), None)
    }

    /// The rest of `plan_trip` once the ends are snapped.
    fn plan_snapped(
        self: Arc<Self>,
        ticket: u64,
        request: TripRequest,
        (start, dest): (engine::Snap, engine::Snap),
        listener: Option<Arc<dyn PlanListener>>,
    ) -> Result<Arc<Trip>, ScenicError> {
        let overtaken = || self.ticket.load(Ordering::SeqCst) != ticket;
        let Some(opened) = &self.opened else {
            return Err(ScenicError::Cancelled);
        };
        let lens = lens_by_id(&request.lens).ok_or_else(|| ScenicError::Decode {
            reason: format!("no lens {}", request.lens),
        })?;
        let weights = effective_weights(lens, request.toggles.into(), &self.available());
        let epoch_ms = request.epoch_ms - request.epoch_ms.rem_euclid(60_000);
        let clock = local_clock(&opened.region.time_zone, epoch_ms);
        let extras = opened.extras(&self.graph);
        let winds = (weights.pollen > 0.0).then(|| {
            opened
                .overlays
                .winds_at(start.point.lat, start.point.lng, epoch_ms)
        });
        let mut router = self.router();
        if overtaken() {
            return Err(ScenicError::Cancelled);
        }
        self.sync_familiar(&mut router, &opened.region.id);
        if !opened.ready(
            &mut router,
            &clock,
            &weights,
            &request.pollen_off,
            &overtaken,
        ) || overtaken()
        {
            return Err(ScenicError::Cancelled);
        }
        let asked_dest: engine::LatLng = request.dest.into();
        let mut previewed = false;
        let mut on_preview = |result: &RouteResult| {
            if previewed || overtaken() {
                return;
            }
            previewed = true;
            if let Some(listener) = &listener {
                let (line, features, bounds) = preview_of(
                    &self.graph,
                    extras.tracks.as_ref(),
                    result,
                    asked_dest,
                    request.dark,
                );
                listener.preview(line, features, bounds);
            }
        };
        let mut load = |layer: usize, tile_x: i64, tile_y: i64| {
            opened
                .overlays
                .decoded(&format!(
                    "tiles/pollen-field/{layer}/14/{tile_x}/{tile_y}.webp"
                ))
                .map(|pixels| pixels.map(|pixels| pixels.to_vec()))
                .map_err(|error| DecodeError::Invalid(error.to_string()))
        };
        let reply = {
            let wind = winds.as_deref().map(|winds| WindRequest {
                winds,
                load: &mut load,
            });
            let future =
                pin!(router.plan_stepwise(&start, &dest, &clock, &weights, wind, &mut on_preview));
            finish_unless_overtaken(future, overtaken)
        };
        let Some(reply) = reply else {
            router.clear_wind();
            return Err(ScenicError::Cancelled);
        };
        drop(router);
        Ok(Arc::new(Trip::new(
            Arc::clone(&self),
            Arc::clone(&self.graph),
            extras,
            lens,
            weights,
            clock,
            (request.start.into(), asked_dest),
            (start.point, winds.unwrap_or_default()),
            reply.plan.routes,
            reply.prepared.transit_missing,
        )))
    }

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
        Ok(Self::over(Router::new(graph, config, feeds), None))
    }

    /// Opens a region's router over the store: fetches and decodes the graph (progress reported)
    /// and nothing else yet. The graph's hashes come from `routing/<region>.version.json`, empty
    /// when it is absent.
    #[uniffi::constructor(name = "open")]
    pub fn open(
        store: Arc<Store>,
        overlays: Arc<Overlays>,
        region: RegionInfo,
        progress: Option<Arc<dyn ProgressListener>>,
    ) -> Result<Arc<Self>, ScenicError> {
        let graph_path = format!("routing/{}.bin", region.id);
        let no_graph = || ScenicError::Fetch {
            path: graph_path.clone(),
            reason: "the data has no such file".to_owned(),
        };
        // Fetched here first, so a download reports its progress.
        if store.file(graph_path.clone(), progress)?.is_none() {
            return Err(no_graph());
        }
        // The overlays' copy, so the region's graph is decoded once for both.
        let graph = overlays.graph(&region.id)?.ok_or_else(no_graph)?;
        let bounds = region.bounds;
        let center = region.center.unwrap_or(LatLng {
            lat: f64::midpoint(bounds.south, bounds.north),
            lng: f64::midpoint(bounds.west, bounds.east),
        });
        let config = CityConfig {
            center: (center.lat, center.lng),
            evergreen: region.evergreen,
            max_ferry_wait_seconds: region.max_ferry_wait_seconds,
            max_transit_wait_seconds: region.max_transit_wait_seconds,
        };
        let mut factors = graph_factors(&graph);
        if region.overlays.iter().any(|overlay| overlay == "pollen") {
            factors.insert(Factor::Pollen);
        }
        let opened = Opened {
            store,
            overlays,
            region,
            factors,
            inputs: Mutex::new(Inputs::default()),
            extras: Mutex::new(None),
        };
        Ok(Arc::new(Self::over(
            Router::shared(graph, config, CityFeeds::default()),
            Some(opened),
        )))
    }

    /// The factor keys this region answers: what the graph carries, plus pollen where the region
    /// has the layer, and familiar where walks are set and some street here reads as familiar.
    pub fn factors(&self) -> Vec<String> {
        let factors = self.available();
        Factor::BY_KEY
            .into_iter()
            .filter(|factor| factors.contains(factor))
            .map(|factor| factor.key().to_owned())
            .collect()
    }

    /// Snaps both ends, reads what the lens needs, plans, and returns the trip. Blocks; call it
    /// off the main thread. `Cancelled` when `cancel_plans` or a newer `plan_trip` overtook it.
    ///
    /// Only a router made by `open` plans trips.
    pub fn plan_trip(
        self: Arc<Self>,
        request: TripRequest,
        listener: Option<Arc<dyn PlanListener>>,
    ) -> Result<Arc<Trip>, ScenicError> {
        let ticket = self.ticket.fetch_add(1, Ordering::SeqCst) + 1;
        let Some(opened) = &self.opened else {
            return Err(ScenicError::Decode {
                reason: "this router was made from files; open it over the store to plan trips"
                    .to_owned(),
            });
        };
        if !inside(&opened.region, request.start) {
            return Err(ScenicError::OutsideRegion {
                end: TripEnd::Start,
            });
        }
        if !inside(&opened.region, request.dest) {
            return Err(ScenicError::OutsideRegion {
                end: TripEnd::Destination,
            });
        }
        let (start, dest) =
            self.index
                .snap_pair(&self.graph, request.start.into(), request.dest.into())?;
        self.plan_snapped(ticket, request, (start, dest), listener)
    }

    /// Prices routes by this device's walks, as the walked-streets switch asks; `None` (the
    /// History switch off) clears the familiarity the router held.
    pub fn set_walks(&self, walks: Option<Arc<Walks>>) {
        let clear = walks.is_none();
        let built = std::mem::replace(&mut *self.walks(), RouterWalks { walks, built: None }).built;
        // Outside the walks' lock, since a plan holds the router while it takes that lock.
        if clear && built.is_some() {
            self.router().set_familiar(None);
        }
    }

    /// Makes every plan in progress return `Cancelled` at its next step.
    pub fn cancel_plans(&self) {
        self.ticket.fetch_add(1, Ordering::SeqCst);
    }

    /// Drops the route cache, as the worker's "reset" does after an end is cleared.
    pub fn reset_cache(&self) {
        self.router().reset_cache();
    }

    /// The graph's edge count.
    pub fn edge_count(&self) -> u32 {
        self.graph.edge_count() as u32
    }

    /// Snaps a trip's two ends onto walking edges in one connected component.
    pub fn snap(&self, start: LatLng, dest: LatLng) -> Result<SnapPair, ScenicError> {
        let (start, dest) = self
            .index
            .snap_pair(&self.graph, start.into(), dest.into())?;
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

/// Polls `future` to its end; None once `overtaken` says so, between steps or after the last.
fn finish_unless_overtaken<T>(
    mut future: Pin<&mut impl Future<Output = T>>,
    overtaken: impl Fn() -> bool,
) -> Option<T> {
    let mut context = Context::from_waker(Waker::noop());
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(_) if overtaken() => break None,
            Poll::Ready(reply) => break Some(reply),
            Poll::Pending if overtaken() => break None,
            Poll::Pending => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::future::ready;
    use std::sync::atomic::Ordering;

    use scenic_core::test_graph::{self, EdgeSpec, GraphSpec, NodeSpec};

    use super::*;
    use crate::overlays::clock::local_clock;
    use crate::store::tests::{BASE, Fixture, HOUR, START, feed_pointer, feeds_url, regions};

    /// A router over the store's `routing/nyc.bin`, a two-node graph, with its own overlays.
    fn open_nyc(fixture: &Fixture) -> (Arc<CityRouter>, Arc<Overlays>) {
        let graph = test_graph::encode(&GraphSpec {
            origin_lng: -73.98,
            origin_lat: 40.75,
            nodes: vec![NodeSpec::default(); 2],
            edges: vec![EdgeSpec::walk(0, 1, 10.0)],
            ..GraphSpec::default()
        });
        fixture.fake.serve_data("g1", "routing/nyc.bin", &graph);
        let overlays = Arc::new(Overlays::over_store(
            Arc::clone(&fixture.store),
            regions(),
            Vec::new(),
        ));
        let nyc = regions().remove(0);
        let router = CityRouter::open(Arc::clone(&fixture.store), Arc::clone(&overlays), nyc, None)
            .expect("a router");
        (router, overlays)
    }

    fn opened(router: &CityRouter) -> &Opened {
        router.opened.as_ref().expect("opened over the store")
    }

    #[test]
    fn the_router_reads_the_graph_the_overlays_decoded() {
        let fixture = Fixture::new("city-graph", &[("routing/nyc.bin", "g1")], &[]);
        let (router, overlays) = open_nyc(&fixture);
        let drawn = overlays.graph("nyc").expect("a read").expect("a graph");
        assert!(Arc::ptr_eq(&router.graph, &drawn));
    }

    #[test]
    fn a_new_unit_map_decodes_the_graph_it_names() {
        let fixture = Fixture::new("city-units", &[("routing/nyc.bin", "g1")], &[]);
        let (_router, overlays) = open_nyc(&fixture);
        let graph = test_graph::encode(&GraphSpec {
            origin_lng: -73.98,
            origin_lat: 40.75,
            nodes: vec![NodeSpec::default(); 3],
            edges: vec![EdgeSpec::walk(0, 1, 10.0), EdgeSpec::walk(1, 2, 10.0)],
            ..GraphSpec::default()
        });
        fixture.fake.serve_data("g2", "routing/nyc.bin", &graph);
        fixture.deploy(&[("routing/nyc.bin", "g2")]);
        let decoded = overlays.graph("nyc").expect("a read").expect("a graph");
        assert_eq!(decoded.node_count(), 3);
    }

    #[test]
    fn extras_are_kept_only_once_every_read_answered() {
        let fixture = Fixture::new(
            "city-extras",
            &[
                ("routing/nyc.bin", "g1"),
                ("landmarks/nyc.bin", "l1"),
                ("art/nyc.bin", "a1"),
            ],
            &[],
        );
        let (router, _overlays) = open_nyc(&fixture);
        let opened = opened(&router);
        let kept = || opened.extras.lock().expect("extras").is_some();
        fixture.fake.offline.store(true, Ordering::Relaxed);
        assert!(opened.extras(&router.graph).landmarks.is_none());
        assert!(!kept());
        // Back online the files are absent, a definite answer.
        fixture.fake.offline.store(false, Ordering::Relaxed);
        opened.extras(&router.graph);
        assert!(kept());
    }

    #[test]
    fn an_overtaken_plan_stops_reading_its_inputs() {
        let fixture = Fixture::new(
            "city-overtaken",
            &[("routing/nyc.bin", "g1"), ("routing/shade", "r1")],
            &[("transit-schedule/nyc.bin", "t1")],
        );
        let (router, _overlays) = open_nyc(&fixture);
        let weights = engine::Weights {
            shade: 1.0,
            allow_transit: true,
            ..engine::Weights::default()
        };
        let clock = local_clock("", START);
        let before = fixture.fake.count();
        // Overtaken once the first read has gone to the network.
        let overtaken = || fixture.fake.count() > before;
        let finished =
            opened(&router).ready(&mut router.router(), &clock, &weights, &[], &overtaken);
        assert!(!finished);
        assert_eq!(
            fixture
                .fake
                .count_of(&format!("{BASE}d/t1/transit-schedule/nyc.bin")),
            0
        );
    }

    #[test]
    fn a_new_feed_pointer_reads_the_timetable_again() {
        let fixture = Fixture::new(
            "city-feeds",
            &[("routing/nyc.bin", "g1")],
            &[("transit-schedule/nyc.bin", "t1")],
        );
        let (router, _overlays) = open_nyc(&fixture);
        let weights = engine::Weights {
            allow_transit: true,
            ..engine::Weights::default()
        };
        let clock = local_clock("", START);
        let ready =
            || opened(&router).ready(&mut router.router(), &clock, &weights, &[], &|| false);
        let url = |hash: &str| format!("{BASE}d/{hash}/transit-schedule/nyc.bin");
        assert!(ready());
        assert!(ready());
        assert_eq!(fixture.fake.count_of(&url("t1")), 1);

        fixture.fake.serve(
            &feeds_url(),
            200,
            &feed_pointer(&[("transit-schedule/nyc.bin", "t2")]),
        );
        fixture.store.refresh(fixture.advance(HOUR));
        assert!(ready());
        assert_eq!(fixture.fake.count_of(&url("t2")), 1);
    }

    /// A TSCH timetable with one everyday service ending on `end_day` and no lanes.
    fn timetable(end_day: u32) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend(20_200_101_u32.to_le_bytes());
        body.extend(end_day.to_le_bytes());
        body.extend([0x7f, 0, 0, 0]);
        let mut bytes = b"TSCH".to_vec();
        bytes.extend([1, 0, 0, 0]);
        for field in [20_200_101, 0, 1, 0, 0, 0, 0, 0, 44 + body.len()] {
            bytes.extend((field as u32).to_le_bytes());
        }
        bytes.extend(body);
        bytes
    }

    #[test]
    fn a_timetable_that_fails_to_load_keeps_the_installed_one_and_is_read_again() {
        let fixture = Fixture::new(
            "city-timetable",
            &[("routing/nyc.bin", "g1")],
            &[("transit-schedule/nyc.bin", "t1")],
        );
        let (router, _overlays) = open_nyc(&fixture);
        let path = "transit-schedule/nyc.bin";
        let first = timetable(20_301_231);
        fixture.fake.serve_data("t1", path, &first);
        let weights = engine::Weights {
            allow_transit: true,
            ..engine::Weights::default()
        };
        let clock = local_clock("", START);
        let ready =
            || opened(&router).ready(&mut router.router(), &clock, &weights, &[], &|| false);
        let installed = || {
            opened(&router)
                .inputs
                .lock()
                .expect("inputs")
                .transit
                .current
                .clone()
        };
        let url = |hash: &str| format!("{BASE}d/{hash}/{path}");
        let new_pointer = |hash: &str| {
            fixture
                .fake
                .serve(&feeds_url(), 200, &feed_pointer(&[(path, hash)]));
            fixture.store.refresh(fixture.advance(HOUR));
        };
        assert!(ready());
        assert_eq!(installed(), Some(first.clone()));

        // A newer copy that won't parse: the old one plans on, and the new one is fetched again.
        fixture.fake.serve_data("t2", path, b"broken");
        new_pointer("t2");
        assert!(ready());
        assert!(router.router().feeds().transit.is_some());
        assert_eq!(installed(), Some(first.clone()));
        assert!(ready());
        assert_eq!(fixture.fake.count_of(&url("t2")), 2);
        assert!(fixture.on_disk(&format!("d/t1/{path}")));

        // A newer copy that fails to download: the old one plans on, and the read is tried again.
        new_pointer("t3");
        fixture.fake.offline.store(true, Ordering::Relaxed);
        assert!(ready());
        assert_eq!(installed(), Some(first.clone()));
        let third = timetable(20_311_231);
        fixture.fake.serve_data("t3", path, &third);
        fixture.fake.offline.store(false, Ordering::Relaxed);
        assert!(ready());
        assert_eq!(installed(), Some(third));
        // The offline try and this one.
        assert_eq!(fixture.fake.count_of(&url("t3")), 2);
        // Once the new copy is read, the copy kept to fall back on goes.
        assert!(!fixture.on_disk(&format!("d/t1/{path}")));
        assert!(ready());
        assert_eq!(fixture.fake.count_of(&url("t3")), 2);
    }

    #[test]
    fn a_timetable_never_read_leaves_the_router_without_one_until_it_loads() {
        let fixture = Fixture::new(
            "city-no-timetable",
            &[("routing/nyc.bin", "g1")],
            &[("transit-schedule/nyc.bin", "t1")],
        );
        let (router, _overlays) = open_nyc(&fixture);
        let weights = engine::Weights {
            allow_transit: true,
            ..engine::Weights::default()
        };
        let clock = local_clock("", START);
        let ready =
            || opened(&router).ready(&mut router.router(), &clock, &weights, &[], &|| false);
        fixture.fake.offline.store(true, Ordering::Relaxed);
        assert!(ready());
        assert!(router.router().feeds().transit.is_none());
        fixture.fake.offline.store(false, Ordering::Relaxed);
        fixture
            .fake
            .serve_data("t1", "transit-schedule/nyc.bin", &timetable(20_301_231));
        assert!(ready());
        assert!(router.router().feeds().transit.is_some());
    }

    #[test]
    fn walks_offer_familiar_and_price_routes_until_cleared() {
        let fixture = Fixture::new("city-walks", &[("routing/nyc.bin", "g1")], &[]);
        fixture.fake.serve_data(
            "g1",
            "routing/nyc.bin",
            &crate::walks::tests::street_graph(),
        );
        let overlays = Arc::new(Overlays::over_store(
            Arc::clone(&fixture.store),
            regions(),
            Vec::new(),
        ));
        let nyc = regions().remove(0);
        let router = CityRouter::open(Arc::clone(&fixture.store), Arc::clone(&overlays), nyc, None)
            .expect("a router");
        let folder = std::env::temp_dir().join(format!("scenic-city-walks-{}", std::process::id()));
        let walks = Walks::open(folder.join("walks.sqlite").display().to_string(), regions())
            .expect("walks");
        let familiar = || router.factors().contains(&"familiar".to_owned());
        let priced = || router.router().fields().familiar.is_some();
        router.set_walks(Some(Arc::clone(&walks)));
        assert!(!familiar());

        // A walk just now, by the system clock the router reads familiarity at.
        let now = now_ms() as i64;
        walks.log(crate::walks::tests::stroll(now - 200_000));
        walks.settle(
            Arc::clone(&fixture.store),
            Arc::clone(&overlays),
            Some("nyc".to_owned()),
            now,
        );
        assert!(familiar());
        router.sync_familiar(&mut router.router(), "nyc");
        assert!(priced());

        router.set_walks(None);
        assert!(!familiar());
        assert!(!priced());
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn a_plan_overtaken_as_it_finishes_answers_nothing() {
        assert_eq!(finish_unless_overtaken(pin!(ready(7)), || false), Some(7));
        assert_eq!(finish_unless_overtaken(pin!(ready(7)), || true), None);
        let polls = Cell::new(0);
        let slow = std::future::poll_fn(|_| {
            polls.set(polls.get() + 1);
            if polls.get() < 3 {
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        });
        assert_eq!(
            finish_unless_overtaken(pin!(slow), || polls.get() >= 2),
            None
        );
        assert_eq!(polls.get(), 2);
    }
}
