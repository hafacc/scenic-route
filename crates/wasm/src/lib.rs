//! The scenic-route core for the web's routing worker (`web/src/routing/worker.ts`), through
//! wasm-bindgen.
//!
//! One [`CityRouter`] per city holds the decoded graph, the feeds the worker hands it and the
//! search state carried between requests. The worker fetches every file itself, since the core
//! reads none: it asks which shade bins and pollen rows a departure needs, fetches them, then makes
//! the request. Answers come back as plain objects shaped like the TS types in
//! `web/src/routing/protocol.ts`, with each route's path as two `Float64Array`s.

#![warn(missing_docs)]

mod wire;

use std::cell::{RefCell, RefMut};
use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};

use js_sys::{Array, Function};
use scenic_core::{
    CityConfig, CityFeeds, DecodeError, DragEnd, FamiliarField, FerrySchedule, Graph,
    GraphIdentity, LocalClock, PollenFeed, PollenIndex, PollenInputs, PollenTable, RouteResult,
    RouteStep, Router, ShadeBins, ShadeInputs, ShedHistory, Snap, TransitSchedule, Weights, Wind,
    WindRequest, gunzip,
};
use wasm_bindgen::prelude::*;

use crate::wire::{ClockWire, ConfigWire, SnapWire, StepWire, WindWire};

// One schedule reads up to 8 bins; 16 holds two, so scrubbing back is free.
const SHADE_BINS_KEPT: usize = 16;

/// Shade bin files the worker has fetched, oldest first.
#[derive(Default)]
struct ShadeFiles {
    files: Vec<(usize, Vec<u8>)>,
}

impl ShadeFiles {
    fn position(&self, index: usize) -> Option<usize> {
        self.files.iter().position(|(held, _)| *held == index)
    }

    // Moves a held file to the newest end, so the eviction is least recently used.
    fn touch(&mut self, index: usize) -> bool {
        match self.position(index) {
            Some(position) => {
                let entry = self.files.remove(position);
                self.files.push(entry);
                true
            }
            None => false,
        }
    }

    fn add(&mut self, index: usize, bytes: Vec<u8>) {
        if let Some(position) = self.position(index) {
            self.files.remove(position);
        }
        self.files.push((index, bytes));
        while self.files.len() > SHADE_BINS_KEPT {
            self.files.remove(0);
        }
    }
}

fn js_error(error: impl std::fmt::Display) -> JsError {
    JsError::new(&error.to_string())
}

fn from_js<Value: serde::de::DeserializeOwned>(value: JsValue) -> Result<Value, JsError> {
    serde_wasm_bindgen::from_value(value).map_err(js_error)
}

fn snap(value: JsValue) -> Result<Snap, JsError> {
    from_js::<SnapWire>(value).map(Snap::from)
}

fn clock(value: JsValue) -> Result<LocalClock, JsError> {
    from_js::<ClockWire>(value).map(LocalClock::from)
}

fn weights(value: JsValue) -> Result<Weights, JsError> {
    from_js(value)
}

fn route_js(result: Option<&RouteResult>) -> Result<JsValue, JsError> {
    result.map_or(Ok(JsValue::NULL), wire::route_result)
}

/// A pollen-field tile layer as the worker hands it over.
enum Tile {
    /// The RGBA bytes, or None where the tile does not exist.
    Fetched(Option<Vec<u8>>),
    /// The fetch failed, so the plan routes without the wind.
    Failed,
}

/// The tiles a plan in progress has been handed, and those it asked for and lacks.
#[derive(Default)]
struct Tiles {
    held: HashMap<(usize, i64, i64), Tile>,
    missing: Vec<(usize, i64, i64)>,
}

impl Tiles {
    fn load(
        &mut self,
        layer: usize,
        tile_x: i64,
        tile_y: i64,
    ) -> Result<Option<Vec<u8>>, DecodeError> {
        let key = (layer, tile_x, tile_y);
        match self.held.get(&key) {
            Some(Tile::Fetched(bytes)) => Ok(bytes.clone()),
            Some(Tile::Failed) => Err(DecodeError::Invalid(format!(
                "pollen tile {layer}/{tile_x}/{tile_y} failed to load"
            ))),
            None => {
                if !self.missing.contains(&key) {
                    self.missing.push(key);
                }
                Err(DecodeError::Invalid(
                    "a pollen tile is still loading".to_owned(),
                ))
            }
        }
    }
}

type PlanFuture = Pin<Box<dyn Future<Output = Result<JsValue, JsError>>>>;

/// A plan started by `planStart`, run one step per `planStep`.
struct PlanTask {
    future: PlanFuture,
    tiles: Rc<RefCell<Tiles>>,
}

/// One city's router, as the web's routing worker drives it.
#[wasm_bindgen]
pub struct CityRouter {
    // Shared with a plan in progress, which holds it borrowed between its steps.
    router: Rc<RefCell<Router>>,
    center: (f64, f64),
    shade_files: Arc<Mutex<ShadeFiles>>,
    plan: Option<PlanTask>,
}

impl CityRouter {
    // Any other call ends a plan in progress, which would otherwise hold the router.
    fn router(&mut self) -> RefMut<'_, Router> {
        self.cancel_plan();
        self.router.borrow_mut()
    }

    fn hold_tile(&mut self, layer: usize, tile_x: i32, tile_y: i32, tile: Tile) {
        if let Some(task) = &self.plan {
            task.tiles
                .borrow_mut()
                .held
                .insert((layer, i64::from(tile_x), i64::from(tile_y)), tile);
        }
    }

    fn cancel_plan(&mut self) {
        if self.plan.take().is_some() {
            self.router.borrow_mut().clear_wind();
        }
    }
}

#[wasm_bindgen]
impl CityRouter {
    /// Decodes a city's graph; `config` is the city's sun center, evergreen flag and wait caps.
    #[wasm_bindgen(constructor)]
    pub fn new(
        graph: Vec<u8>,
        hash: String,
        key_hash: String,
        config: JsValue,
    ) -> Result<CityRouter, JsError> {
        let config: ConfigWire = from_js(config)?;
        let graph = Graph::decode(graph, GraphIdentity { hash, key_hash }).map_err(js_error)?;
        let config = CityConfig::from(config);
        Ok(Self {
            router: Rc::new(RefCell::new(Router::new(
                graph,
                config,
                CityFeeds::default(),
            ))),
            center: config.center,
            shade_files: Arc::default(),
            plan: None,
        })
    }

    /// The graph's edge count.
    #[wasm_bindgen(js_name = edgeCount)]
    pub fn edge_count(&mut self) -> usize {
        self.router().graph().edge_count()
    }

    /// Installs the transit timetables, or none; `past` only when the departure needs it.
    #[wasm_bindgen(js_name = setTransit)]
    pub fn set_transit(
        &mut self,
        current: Option<Vec<u8>>,
        past: Option<Vec<u8>>,
    ) -> Result<(), JsError> {
        let schedule = current
            .map(|current| TransitSchedule::from_bytes(&current, past.as_deref()))
            .transpose()
            .map_err(js_error)?;
        self.router().set_transit(schedule);
        Ok(())
    }

    /// Whether the departure comes before the installed transit record, so it needs the past file.
    #[wasm_bindgen(js_name = transitNeedsPast)]
    pub fn transit_needs_past(&mut self, clock: JsValue) -> Result<bool, JsError> {
        let clock = self::clock(clock)?;
        Ok(self
            .router()
            .feeds()
            .transit
            .as_ref()
            .is_some_and(|schedule| schedule.needs_past(&clock)))
    }

    /// Installs the ferry timetables, or none; `past` only when the departure needs it.
    #[wasm_bindgen(js_name = setFerries)]
    pub fn set_ferries(
        &mut self,
        current: Option<Vec<u8>>,
        past: Option<Vec<u8>>,
    ) -> Result<(), JsError> {
        let schedule = current
            .map(|current| FerrySchedule::from_bytes(&current, past.as_deref()))
            .transpose()
            .map_err(js_error)?;
        self.router().set_ferries(schedule);
        Ok(())
    }

    /// Whether the departure comes before the installed ferry record, so it needs the past file.
    #[wasm_bindgen(js_name = ferriesNeedPast)]
    pub fn ferries_need_past(&mut self, clock: JsValue) -> Result<bool, JsError> {
        let clock = self::clock(clock)?;
        Ok(self
            .router()
            .feeds()
            .ferries
            .as_ref()
            .is_some_and(|schedule| schedule.needs_past(&clock)))
    }

    /// Installs the scaffolding history (`sheds/<city>/sheds.tsv`), or none.
    #[wasm_bindgen(js_name = setSheds)]
    pub fn set_sheds(&mut self, text: Option<String>) -> Result<(), JsError> {
        let history = text
            .map(|text| ShedHistory::parse(&text))
            .transpose()
            .map_err(js_error)?;
        self.router().set_sheds(history);
        Ok(())
    }

    /// Installs the shade bake's `bins.json`, or none; bin files come through `addShadeBin`.
    #[wasm_bindgen(js_name = setShade)]
    pub fn set_shade(&mut self, bins: Option<Vec<u8>>) -> Result<(), JsError> {
        let Some(bins) = bins else {
            self.router().set_shade(None);
            return Ok(());
        };
        let bins = ShadeBins::parse(&bins).map_err(js_error)?;
        let files = Arc::clone(&self.shade_files);
        self.router().set_shade(Some(ShadeInputs {
            bins,
            load: Box::new(move |index| {
                let files = files.lock().unwrap_or_else(PoisonError::into_inner);
                files
                    .position(index)
                    .map(|position| files.files[position].1.clone())
                    .ok_or_else(|| {
                        DecodeError::Invalid(format!("shade bin {index} was not fetched"))
                    })
            }),
        }));
        Ok(())
    }

    /// The shade bin files the departure reads that have not been added yet.
    #[wasm_bindgen(js_name = missingShadeBins)]
    pub fn missing_shade_bins(&mut self, clock: JsValue) -> Result<Vec<usize>, JsError> {
        let clock = self::clock(clock)?;
        self.cancel_plan();
        let router = self.router.borrow();
        let Some(bins) = router.shade_bins() else {
            return Ok(Vec::new());
        };
        let mut files = self
            .shade_files
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Ok(bins
            .files_for(clock.epoch_ms as f64, self.center)
            .into_iter()
            .filter(|&index| !files.touch(index))
            .collect())
    }

    /// Adds one fetched shade bin file, `routing/shade/<city>/<index>.bin`.
    #[wasm_bindgen(js_name = addShadeBin)]
    pub fn add_shade_bin(&mut self, index: usize, bytes: Vec<u8>) {
        self.shade_files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .add(index, bytes);
    }

    /// Installs the pollen inputs from the tree-cover manifest's JSON, the city's
    /// `routing/pollen/<city>/index.json` and this year's feed; rows come through `addPollenRow`.
    /// Installs none when the manifest has no pollen table for the city.
    #[wasm_bindgen(js_name = setPollen)]
    pub fn set_pollen(
        &mut self,
        manifest: &str,
        city: &str,
        index: &[u8],
        feed: Option<Vec<u8>>,
    ) -> Result<(), JsError> {
        let table = PollenTable::from_manifest(manifest.as_bytes(), city).map_err(js_error)?;
        let inputs = match table {
            None => None,
            Some(table) => Some(PollenInputs {
                table,
                feed: feed.and_then(|feed| PollenFeed::parse(&feed)),
                index: PollenIndex::parse(index).map_err(js_error)?,
                rows: Default::default(),
            }),
        };
        self.router().set_pollen(inputs);
        Ok(())
    }

    /// The pollen slot rows the departure reads that have not been added yet.
    #[wasm_bindgen(js_name = missingPollenRows)]
    pub fn missing_pollen_rows(&mut self, clock: JsValue) -> Result<Vec<usize>, JsError> {
        Ok(self.router().missing_pollen_rows(&self::clock(clock)?))
    }

    /// Adds one fetched slot row, `routing/pollen/<city>/<slot>.bin.gz`, still gzipped.
    #[wasm_bindgen(js_name = addPollenRow)]
    pub fn add_pollen_row(&mut self, slot: usize, gzipped: &[u8]) -> Result<(), JsError> {
        let row = gunzip(gzipped).map_err(js_error)?;
        self.router().add_pollen_row(slot, row);
        Ok(())
    }

    /// The pollen genera the legend has switched off, which every charge leaves out.
    #[wasm_bindgen(js_name = setPollenOff)]
    pub fn set_pollen_off(&mut self, off: Vec<String>) {
        self.router()
            .set_pollen_off(off.into_iter().collect::<BTreeSet<_>>());
    }

    /// The page's per-edge familiarity bytes, or none once the reader opts out or forgets.
    #[wasm_bindgen(js_name = setFamiliar)]
    pub fn set_familiar(&mut self, edges: Option<Vec<u8>>) {
        self.router()
            .set_familiar(edges.and_then(FamiliarField::from_bytes));
    }

    /// Builds the departure's fields; returns what was rebuilt and which fields are in place.
    pub fn prepare(&mut self, clock: JsValue, weights: JsValue) -> Result<JsValue, JsError> {
        let clock = self::clock(clock)?;
        let weights = self::weights(weights)?;
        let mut router = self.router();
        let report = router.prepare(&clock, &weights);
        wire::prepare_report(&report, router.fields())
    }

    /// One search under the prepared fields, its result carrying the priced `cost`; null when no
    /// route is finite.
    pub fn search(
        &mut self,
        start: JsValue,
        dest: JsValue,
        weights: JsValue,
    ) -> Result<JsValue, JsError> {
        let result = self
            .router()
            .search(&snap(start)?, &snap(dest)?, &self::weights(weights)?);
        route_js(result.as_ref())
    }

    /// Starts a plan request: the cards, leaned by `winds` (the departure hour's and the next
    /// two's, null where unknown) when the lens prices pollen. `planStep` runs it; any other call
    /// drops it.
    ///
    /// `preview` is handed the first card's route as soon as it is found, possibly more than once.
    #[wasm_bindgen(js_name = planStart)]
    // The plan holds the router between its steps; every other call drops the plan first.
    #[allow(clippy::await_holding_refcell_ref)]
    pub fn plan_start(
        &mut self,
        start: JsValue,
        dest: JsValue,
        clock: JsValue,
        weights: JsValue,
        winds: JsValue,
        preview: Function,
    ) -> Result<(), JsError> {
        self.cancel_plan();
        let start = snap(start)?;
        let dest = snap(dest)?;
        let clock = self::clock(clock)?;
        let weights = self::weights(weights)?;
        let winds: Option<Vec<Option<Wind>>> = if winds.is_undefined() || winds.is_null() {
            None
        } else {
            Some(
                from_js::<Vec<Option<WindWire>>>(winds)?
                    .into_iter()
                    .map(|wind| wind.map(Wind::from))
                    .collect(),
            )
        };
        let router = Rc::clone(&self.router);
        let tiles = Rc::new(RefCell::new(Tiles::default()));
        let loader_tiles = Rc::clone(&tiles);
        let future = async move {
            let mut router = router.borrow_mut();
            let mut load = |layer: usize, tile_x: i64, tile_y: i64| {
                loader_tiles.borrow_mut().load(layer, tile_x, tile_y)
            };
            let mut preview_error = None;
            let mut on_preview = |result: &RouteResult| {
                let sent = wire::route_result(result)
                    .map_err(JsValue::from)
                    .and_then(|value| preview.call1(&JsValue::NULL, &value));
                if let Err(error) = sent {
                    preview_error.get_or_insert(error);
                }
            };
            let reply = router
                .plan_stepwise(
                    &start,
                    &dest,
                    &clock,
                    &weights,
                    winds.as_deref().map(|winds| WindRequest {
                        winds,
                        load: &mut load,
                    }),
                    &mut on_preview,
                )
                .await;
            if let Some(error) = preview_error {
                return Err(JsError::new(&format!("the preview threw: {error:?}")));
            }
            wire::plan_reply(&reply)
        };
        self.plan = Some(PlanTask {
            future: Box::pin(future),
            tiles,
        });
        Ok(())
    }

    /// Runs the started plan to its next pause: `{ plan }` once it is done; `{ missing: [[layer,
    /// x, y], ...] }` when it needs pollen-field tiles, which go in through `addTile` or
    /// `failTile` before the next step; otherwise undefined, after one search.
    #[wasm_bindgen(js_name = planStep)]
    pub fn plan_step(&mut self) -> Result<JsValue, JsError> {
        let Some(task) = self.plan.as_mut() else {
            return Err(JsError::new("no plan is in progress"));
        };
        let mut context = Context::from_waker(Waker::noop());
        match task.future.as_mut().poll(&mut context) {
            Poll::Ready(plan) => {
                self.plan = None;
                let answer = js_sys::Object::new();
                js_sys::Reflect::set(&answer, &"plan".into(), &plan?)
                    .map_err(|_| JsError::new("could not build the plan answer"))?;
                Ok(answer.into())
            }
            Poll::Pending => {
                let missing = std::mem::take(&mut task.tiles.borrow_mut().missing);
                if missing.is_empty() {
                    return Ok(JsValue::UNDEFINED);
                }
                let tiles = Array::new();
                for (layer, tile_x, tile_y) in missing {
                    tiles.push(&Array::of3(
                        &JsValue::from(layer as f64),
                        &JsValue::from(tile_x as f64),
                        &JsValue::from(tile_y as f64),
                    ));
                }
                let answer = js_sys::Object::new();
                js_sys::Reflect::set(&answer, &"missing".into(), &tiles)
                    .map_err(|_| JsError::new("could not build the plan answer"))?;
                Ok(answer.into())
            }
        }
    }

    /// Hands the plan in progress a z14 pollen-field tile layer's RGBA bytes, or none where the
    /// tile does not exist.
    #[wasm_bindgen(js_name = addTile)]
    pub fn add_tile(&mut self, layer: usize, tile_x: i32, tile_y: i32, rgba: Option<Vec<u8>>) {
        self.hold_tile(layer, tile_x, tile_y, Tile::Fetched(rgba));
    }

    /// Tells the plan in progress a tile could not be fetched, so it plans without the wind.
    #[wasm_bindgen(js_name = failTile)]
    pub fn fail_tile(&mut self, layer: usize, tile_x: i32, tile_y: i32) {
        self.hold_tile(layer, tile_x, tile_y, Tile::Failed);
    }

    /// Drops the plan in progress, if any, and the wind it may have put on the field.
    #[wasm_bindgen(js_name = planCancel)]
    pub fn plan_cancel(&mut self) {
        self.cancel_plan();
    }

    /// Answers a route request through the slider cache: `{ result, changed, shadeRebuilt,
    /// shadeLost }`.
    pub fn route(
        &mut self,
        start: JsValue,
        dest: JsValue,
        clock: JsValue,
        weights: JsValue,
    ) -> Result<JsValue, JsError> {
        let reply = self.router().answer_route(&scenic_core::RouteRequest {
            clock: self::clock(clock)?,
            weights: self::weights(weights)?,
            start: snap(start)?,
            dest: snap(dest)?,
        });
        wire::route_reply(&reply)
    }

    /// Begins a drag of one end, "start" or "dest"; the first move builds the drag's solver.
    #[wasm_bindgen(js_name = dragStart)]
    pub fn drag_start(&mut self, which: &str) {
        self.router().drag_start(if which == "start" {
            DragEnd::Start
        } else {
            DragEnd::Dest
        });
    }

    /// Answers one drag frame, as `route` answers; `anchor_seconds` is 0 for a destination drag
    /// and the drawn route's trip time for a start drag.
    #[wasm_bindgen(js_name = dragMove)]
    pub fn drag_move(
        &mut self,
        anchor: JsValue,
        moving: JsValue,
        clock: JsValue,
        weights: JsValue,
        anchor_seconds: f64,
    ) -> Result<JsValue, JsError> {
        let reply = self.router().answer_drag(&scenic_core::DragRequest {
            clock: self::clock(clock)?,
            weights: self::weights(weights)?,
            anchor: snap(anchor)?,
            moving: snap(moving)?,
            anchor_seconds,
        });
        wire::route_reply(&reply)
    }

    /// Ends a drag, dropping its solver.
    #[wasm_bindgen(js_name = dragEnd)]
    pub fn drag_end(&mut self) {
        self.router().drag_end();
    }

    /// The Google Maps pins along a route's steps: `{ waypoints, lostSeconds, candidateCount,
    /// rides }`.
    pub fn waypoints(
        &mut self,
        clock: JsValue,
        weights: JsValue,
        steps: JsValue,
    ) -> Result<JsValue, JsError> {
        let steps: Vec<RouteStep> = from_js::<Vec<StepWire>>(steps)?
            .into_iter()
            .map(RouteStep::try_from)
            .collect::<Result<_, _>>()?;
        let plan =
            self.router()
                .answer_waypoints(&self::clock(clock)?, &self::weights(weights)?, &steps);
        wire::waypoint_plan(&plan)
    }

    /// Forgets every cached route, so an endpoint drop's route is never read as unchanged.
    #[wasm_bindgen(js_name = resetCache)]
    pub fn reset_cache(&mut self) {
        self.router().reset_cache();
    }

    /// Drops the last wind plan's kept rows and takes any wind off the pollen field.
    #[wasm_bindgen(js_name = clearWind)]
    pub fn clear_wind(&mut self) {
        self.router().clear_wind();
    }
}
