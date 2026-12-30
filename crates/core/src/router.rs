//! One city's router: the graph, its feeds, the departure's fields and the search's reusable state;
//! a port of `RoutingEngine` (web/src/routing/engine.ts) and `RouteContexts` (contexts.ts).

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::alternatives::Plan;
use crate::calendar::LocalClock;
use crate::cost::{
    DEFAULT_MAX_FERRY_WAIT_SECONDS, DEFAULT_MAX_TRANSIT_WAIT_SECONDS, Network, RouteFields, Weights,
};
use crate::error::DecodeError;
use crate::familiar::FamiliarField;
use crate::ferry::FerrySchedule;
use crate::graph::Graph;
use crate::phenology::canopy_tau;
use crate::pollen::{PollenField, PollenInputs, PollenWind};
use crate::pollen_wind::{PlaneCache, TileLoader, Wind, WindKeep, WindStats, wind_applies};
use crate::route_cache::{CachedRoute, RouteCache};
use crate::search::{
    RouteResult, RouteSolver, RouteStep, SearchLabels, find_route, network_meters_to,
    rebuild_route, reverse_result,
};
use crate::shade::{ShadeBins, ShadeField};
use crate::sheds::{ShedField, ShedHistory};
use crate::snap::{Snap, haversine_meters};
use crate::stepwise::run_to_end;
use crate::transit::TransitSchedule;
use crate::waypoints::{WaypointPlan, plan_waypoints};

// The network estimate settles this multiple of the straight line, since settling all of a city
// took longer than the searches it saved.
const NETWORK_RADIUS_MULTIPLE: f64 = 3.0;

/// What the core needs to know about a city beyond its files (from `shared/fixtures/cities.json`).
#[derive(Clone, Copy, Debug, Default)]
pub struct CityConfig {
    /// Where the sun is seen from, as (lat, lng).
    pub center: (f64, f64),
    /// Trees keep their leaves all year, for rain as for shade.
    pub evergreen: bool,
    /// The city's cap on a pier wait, when it sets one.
    pub max_ferry_wait_seconds: Option<f64>,
    /// The city's cap on a platform wait, when it sets one.
    pub max_transit_wait_seconds: Option<f64>,
}

/// Reads one shade bin file, `routing/shade/<city>/<index>.bin`, by its index.
pub type ShadeBinLoader = Box<dyn FnMut(usize) -> Result<Vec<u8>, DecodeError> + Send>;

/// A city's shade bake: which sun positions it holds, and a way to read each one's bin file.
pub struct ShadeInputs {
    /// `routing/shade/<city>/bins.json`.
    pub bins: ShadeBins,
    /// Called for the few bins a departure's schedule reaches.
    pub load: ShadeBinLoader,
}

/// A city's decoded feeds; a missing one routes as the web does when that file can't be read.
#[derive(Default)]
pub struct CityFeeds {
    /// The shade bake, for sun and shade lenses.
    pub shade: Option<ShadeInputs>,
    /// `transit-schedule/<city>.bin`.
    pub transit: Option<TransitSchedule>,
    /// `ferry-schedule/<city>.bin`.
    pub ferries: Option<FerrySchedule>,
    /// `sheds/<city>/sheds.tsv`, for a city that has scaffolding.
    pub sheds: Option<ShedHistory>,
    /// The pollen table, feed, index and rows, for a city with the pollen layer.
    pub pollen: Option<PollenInputs>,
}

/// What `prepare` could not build; each leaves its field off, as the web's catch blocks do.
#[derive(Debug, Default)]
pub struct PrepareReport {
    /// The shed file was unusable, so shelter reads the canopy alone.
    pub sheds: Option<DecodeError>,
    /// The pollen inputs were unusable, so pollen prices nothing.
    pub pollen: Option<DecodeError>,
    /// The shade bake was missing or unusable, so this departure carries no sun or shade bias.
    pub shade: Option<DecodeError>,
    /// A field was rebuilt, so weight brackets and any drag solver are stale.
    pub rebuilt: bool,
    /// The shade field was (re)built on this call.
    pub shade_rebuilt: bool,
    /// The lens rides trains the city has, but no subway timetable is installed, so this
    /// departure plans without them.
    pub transit_missing: bool,
}

/// A city's router; `prepare` for a departure and weights, then `search` any number of trips.
///
/// Mirrors the web's engine: fields are rebuilt only when their key moves (the day for sheds and
/// pollen, the departure for timetables), and one backward network search serves every search to
/// the same destination within its radius.
///
/// ```no_run
/// # use scenic_core::*;
/// # fn plan(graph: Graph, start: Snap, dest: Snap, clock: LocalClock, weights: Weights) {
/// let mut router = Router::new(graph, CityConfig::default(), CityFeeds::default());
/// router.prepare(&clock, &weights);
/// let route = router.search(&start, &dest, &weights);
/// # }
/// ```
pub struct Router {
    pub(crate) graph: Arc<Graph>,
    config: CityConfig,
    feeds: CityFeeds,
    pub(crate) fields: RouteFields,
    shade_key: Option<i64>,
    shed_day: Option<i64>,
    ferry_key: Option<i64>,
    transit_key: Option<i64>,
    pollen_key: Option<(i64, BTreeSet<String>)>,
    pollen_off: BTreeSet<String>,
    drag_which: DragEnd,
    drag_solver: Option<RouteSolver>,
    labels: SearchLabels,
    network_key: Option<(usize, u64)>,
    network_radius: f64,
    network_meters: Vec<f32>,
    route_cache: RouteCache,
    // Bumped whenever the pollen field is replaced, so kept wind rows know the day they were built on.
    pub(crate) pollen_generation: u64,
    pub(crate) wind_keep: Option<WindKeep>,
    pub(crate) wind_planes: PlaneCache,
}

/// The wind a plan request carries for the pollen lean, and where its tiles come from.
pub struct WindRequest<'a> {
    /// The departure hour's wind and the next two's; None where the forecast says nothing.
    pub winds: &'a [Option<Wind>],
    /// Reads a z14 pollen-field tile layer.
    pub load: &'a mut TileLoader<'a>,
}

/// The worker's answer to a plan request.
#[derive(Debug)]
pub struct PlanReply {
    /// What the departure's prepare could not build.
    pub prepared: PrepareReport,
    /// The cards.
    pub plan: Plan,
    /// What the wind lean did, when it applied.
    pub wind: Option<WindStats>,
}

impl Router {
    /// A router over a decoded graph and its feeds.
    pub fn new(graph: Graph, config: CityConfig, feeds: CityFeeds) -> Self {
        Self::shared(Arc::new(graph), config, feeds)
    }

    /// A router over a graph other readers hold too, so it is decoded once.
    pub fn shared(graph: Arc<Graph>, config: CityConfig, feeds: CityFeeds) -> Self {
        let fields = RouteFields {
            max_ferry_wait_seconds: config
                .max_ferry_wait_seconds
                .unwrap_or(DEFAULT_MAX_FERRY_WAIT_SECONDS),
            max_transit_wait_seconds: config
                .max_transit_wait_seconds
                .unwrap_or(DEFAULT_MAX_TRANSIT_WAIT_SECONDS),
            ..RouteFields::default()
        };
        Self {
            labels: SearchLabels::new(graph.node_count()),
            graph,
            config,
            feeds,
            fields,
            shade_key: None,
            shed_day: None,
            ferry_key: None,
            transit_key: None,
            pollen_key: None,
            pollen_off: BTreeSet::new(),
            drag_which: DragEnd::Dest,
            drag_solver: None,
            network_key: None,
            network_radius: 0.0,
            network_meters: Vec::new(),
            route_cache: RouteCache::default(),
            pollen_generation: 0,
            wind_keep: None,
            wind_planes: PlaneCache::default(),
        }
    }

    /// The graph.
    pub fn graph(&self) -> &Graph {
        &self.graph
    }

    /// The graph, shared, for reading while the router plans.
    pub fn shared_graph(&self) -> Arc<Graph> {
        Arc::clone(&self.graph)
    }

    /// The prepared fields.
    pub fn fields(&self) -> &RouteFields {
        &self.fields
    }

    /// The graph and prepared fields together, as the cost model reads them.
    pub fn network(&self) -> Network<'_> {
        Network {
            graph: &self.graph,
            fields: &self.fields,
        }
    }

    /// The city's feeds as handed over.
    pub fn feeds(&self) -> &CityFeeds {
        &self.feeds
    }

    /// Replaces the city's shade bake; the next prepare that prices sun or shade rebuilds its field.
    pub fn set_shade(&mut self, shade: Option<ShadeInputs>) {
        self.feeds.shade = shade;
        self.shade_key = None;
    }

    /// The shade bake's sun positions, when the city has one.
    pub fn shade_bins(&self) -> Option<&ShadeBins> {
        self.feeds.shade.as_ref().map(|inputs| &inputs.bins)
    }

    /// Replaces the transit timetables; the next prepare that rides rebuilds the departure's.
    pub fn set_transit(&mut self, transit: Option<TransitSchedule>) {
        self.feeds.transit = transit;
        self.transit_key = None;
    }

    /// Replaces the ferry timetables; the next prepare that sails rebuilds the departure's.
    pub fn set_ferries(&mut self, ferries: Option<FerrySchedule>) {
        self.feeds.ferries = ferries;
        self.ferry_key = None;
    }

    /// Replaces the scaffolding history; the next prepare that reads sheds rebuilds the day's.
    pub fn set_sheds(&mut self, sheds: Option<ShedHistory>) {
        self.feeds.sheds = sheds;
        self.shed_day = None;
    }

    /// Replaces the pollen inputs; the next prepare that prices pollen rebuilds the day's field.
    pub fn set_pollen(&mut self, pollen: Option<PollenInputs>) {
        self.feeds.pollen = pollen;
        self.pollen_key = None;
    }

    /// The slot rows the departure's pollen field reads that the inputs lack, so a caller that
    /// fetches them on demand can add them before the prepare; empty without pollen inputs.
    pub fn missing_pollen_rows(&self, clock: &LocalClock) -> Vec<usize> {
        self.feeds.pollen.as_ref().map_or_else(Vec::new, |inputs| {
            inputs.missing_rows(clock, &self.pollen_off)
        })
    }

    /// Adds one ungzipped slot row to the pollen inputs; the next prepare that prices pollen
    /// rebuilds the day's field.
    pub fn add_pollen_row(&mut self, slot: usize, row: Vec<u8>) {
        if let Some(inputs) = &mut self.feeds.pollen {
            inputs.rows.insert(slot, row);
            self.pollen_key = None;
        }
    }

    /// Installs or clears this device's walk familiarity; every drag solver priced the old one.
    pub fn set_familiar(&mut self, field: Option<FamiliarField>) {
        self.fields.familiar = field;
        self.route_cache = RouteCache::default();
        self.drag_solver = None;
    }

    /// Switches pollen genera off by key; the next prepare rebuilds the field.
    pub fn set_pollen_off(&mut self, off: BTreeSet<String>) {
        self.pollen_off = off;
        self.route_cache = RouteCache::default();
        self.drag_solver = None;
    }

    /// Puts wind rows on the prepared pollen field, or takes them off; returns whether anything changed.
    ///
    /// New rows always count as a change, as a new object does in the web's identity test.
    pub fn set_pollen_wind(&mut self, wind: Option<PollenWind>) -> bool {
        match &mut self.fields.pollen {
            Some(field) if wind.is_some() || field.wind().is_some() => {
                field.set_wind(wind);
                self.route_cache = RouteCache::default();
                self.drag_solver = None;
                true
            }
            _ => false,
        }
    }

    /// Builds the fields a departure and weight vector read: sun, sheds, timetables and pollen.
    ///
    /// Each is keyed as the web's `RouteContexts` keys it: the sun and timetables on the minute,
    /// sheds on the day (re-aimed at the sun every call), pollen on the day and the genera off.
    pub fn prepare(&mut self, clock: &LocalClock, weights: &Weights) -> PrepareReport {
        let mut report = PrepareReport::default();
        let day = clock.epoch_day();
        let tick = clock.tick();
        let departure_ms = clock.epoch_ms as f64;
        let mut rebuilt = false;

        if weights.shade == 0.0 {
            self.fields.shade = None;
            self.shade_key = None;
        } else if self.shade_key != Some(tick) {
            report.shade_rebuilt = true;
            let built = match &mut self.feeds.shade {
                None => Err(DecodeError::Invalid(
                    "no shade bake for this city".to_owned(),
                )),
                Some(inputs) => ShadeField::build(
                    &inputs.bins,
                    self.graph.edge_count(),
                    departure_ms,
                    self.config.center,
                    canopy_tau(clock, self.config.evergreen),
                    &mut inputs.load,
                ),
            };
            match built {
                Ok(field) => {
                    self.shade_key = Some(tick);
                    self.fields.shade = field;
                    rebuilt = true;
                }
                // Unkeyed, so the next prepare tries again, as a bin fetched by then may let it.
                Err(error) => {
                    report.shade = Some(error);
                    rebuilt |= self.fields.shade.take().is_some();
                }
            }
        }

        if weights.shade == 0.0 && weights.shelter == 0.0 && weights.allow_sheds {
            self.fields.sheds = None;
            self.shed_day = None;
        } else {
            if self.shed_day != Some(day) {
                self.shed_day = Some(day);
                rebuilt = true;
                let built = ShedField::build(
                    &self.graph,
                    self.feeds.sheds.as_ref(),
                    clock,
                    self.config.evergreen,
                );
                self.fields.sheds = Some(built.unwrap_or_else(|error| {
                    report.sheds = Some(error);
                    ShedField::without_decks(&self.graph, clock, self.config.evergreen)
                }));
            }
            if let Some(sheds) = &mut self.fields.sheds {
                sheds.aim(departure_ms, self.config.center);
            }
        }

        if weights.allow_ferries && !self.graph.ferry_edges().is_empty() {
            if self.ferry_key != Some(tick) {
                self.ferry_key = Some(tick);
                rebuilt = true;
                self.fields.ferries = self
                    .feeds
                    .ferries
                    .as_ref()
                    .and_then(|schedule| schedule.timetable(&self.graph, clock));
            }
        } else {
            self.fields.ferries = None;
            self.ferry_key = None;
        }

        let rides = weights.allow_transit && !self.graph.board_edges().is_empty();
        report.transit_missing = rides && self.feeds.transit.is_none();
        if rides {
            if self.transit_key != Some(tick) {
                self.transit_key = Some(tick);
                rebuilt = true;
                self.fields.transit = self
                    .feeds
                    .transit
                    .as_ref()
                    .and_then(|schedule| schedule.timetable(clock));
            }
        } else {
            self.fields.transit = None;
            self.transit_key = None;
        }

        let pollen_key = (day, self.pollen_off.clone());
        if weights.pollen == 0.0 {
            self.fields.pollen = None;
            self.pollen_generation += 1;
            self.pollen_key = None;
        } else if self.pollen_key.as_ref() != Some(&pollen_key) {
            self.pollen_key = Some(pollen_key);
            match &self.feeds.pollen {
                None => {
                    // The web's fetch fails, which drops the field and unkeys it.
                    self.pollen_key = None;
                    self.pollen_generation += 1;
                    rebuilt |= self.fields.pollen.take().is_some();
                }
                Some(inputs) => {
                    match PollenField::build(
                        inputs,
                        self.graph.edge_count(),
                        clock,
                        &self.pollen_off,
                    ) {
                        Ok(field) => {
                            self.fields.pollen = field;
                            self.pollen_generation += 1;
                            rebuilt = true;
                        }
                        Err(error) => {
                            report.pollen = Some(error);
                            // Unkeyed, so the next prepare tries again.
                            self.pollen_key = None;
                            self.pollen_generation += 1;
                            rebuilt |= self.fields.pollen.take().is_some();
                        }
                    }
                }
            }
        }

        if rebuilt {
            self.route_cache = RouteCache::default();
            self.drag_solver = None;
        }
        report.rebuilt = rebuilt;
        report
    }

    /// The least-cost route between two snaps under the prepared fields, or None if none is finite.
    pub fn search(&mut self, start: &Snap, dest: &Snap, weights: &Weights) -> Option<RouteResult> {
        let radius = NETWORK_RADIUS_MULTIPLE
            * haversine_meters(
                start.point.lat,
                start.point.lng,
                dest.point.lat,
                dest.point.lng,
            );
        let key = (dest.edge, dest.meters_from_a.to_bits());
        if self.network_key != Some(key) || radius > self.network_radius {
            self.network_key = Some(key);
            self.network_radius = radius;
            self.network_meters = network_meters_to(&self.graph, dest, radius);
        }
        if self.labels.node_count() != self.graph.node_count() {
            self.labels = SearchLabels::new(self.graph.node_count());
        }
        let network = Network {
            graph: &self.graph,
            fields: &self.fields,
        };
        find_route(
            &network,
            start,
            dest,
            weights,
            &mut self.labels,
            Some(&self.network_meters),
        )
    }
}

impl Router {
    /// Answers a plan request as the worker does: prepares the departure, then plans the cards,
    /// leaning the pollen with the wind when the request carries some and the lens prices pollen.
    pub fn plan(
        &mut self,
        start: &Snap,
        dest: &Snap,
        clock: &LocalClock,
        weights: &Weights,
        wind: Option<WindRequest>,
    ) -> PlanReply {
        self.plan_previewed(start, dest, clock, weights, wind, &mut |_| {})
    }

    /// As [`Router::plan`], handing `preview` the first card's route as soon as it is found, so a
    /// map can draw it while the rest of the plan runs; it may be called more than once.
    pub fn plan_previewed(
        &mut self,
        start: &Snap,
        dest: &Snap,
        clock: &LocalClock,
        weights: &Weights,
        wind: Option<WindRequest>,
        preview: &mut dyn FnMut(&RouteResult),
    ) -> PlanReply {
        run_to_end(self.plan_steps(start, dest, clock, weights, wind, preview, false))
    }

    /// As [`Router::plan_previewed`], one step at a time, for a host that fetches the pollen tiles
    /// itself and must stay responsive.
    ///
    /// The future is pending, already woken, after each search and whenever the wind lean failed
    /// to build: a host whose tile loader fails the tiles it lacks, noting them, fetches those before
    /// polling again, and the build is tried once more; a tile still failing then leaves the plan
    /// on the core. Dropping the future drops the plan, possibly with the wind still on the field,
    /// which [`Router::clear_wind`] takes off.
    pub async fn plan_stepwise(
        &mut self,
        start: &Snap,
        dest: &Snap,
        clock: &LocalClock,
        weights: &Weights,
        wind: Option<WindRequest<'_>>,
        preview: &mut dyn FnMut(&RouteResult),
    ) -> PlanReply {
        self.plan_steps(start, dest, clock, weights, wind, preview, true)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn plan_steps(
        &mut self,
        start: &Snap,
        dest: &Snap,
        clock: &LocalClock,
        weights: &Weights,
        wind: Option<WindRequest<'_>>,
        preview: &mut dyn FnMut(&RouteResult),
        waits_for_tiles: bool,
    ) -> PlanReply {
        let prepared = self.prepare(clock, weights);
        match wind {
            Some(request) if wind_applies(self.fields.pollen.as_ref(), weights, request.winds) => {
                let (plan, keep, stats) = self
                    .plan_with_wind(
                        start,
                        dest,
                        weights,
                        clock.epoch_ms as f64,
                        request,
                        preview,
                        waits_for_tiles,
                    )
                    .await;
                self.wind_keep = keep;
                PlanReply {
                    prepared,
                    plan,
                    wind: Some(stats),
                }
            }
            _ => {
                self.wind_keep = None;
                self.set_pollen_wind(None);
                PlanReply {
                    prepared,
                    plan: self.plan_routes(start, dest, weights, preview).await,
                    wind: None,
                }
            }
        }
    }

    /// The route under the prepared fields, from the slider cache where the samples bracket it.
    pub fn route(&mut self, start: &Snap, dest: &Snap, weights: &Weights) -> CachedRoute {
        let mut cache = std::mem::take(&mut self.route_cache);
        let answer = cache.route(start, dest, weights, |quantized| {
            self.search(start, dest, quantized)
        });
        self.route_cache = cache;
        answer
    }

    /// Drops the last wind plan's kept rows and takes any wind off the field.
    pub fn clear_wind(&mut self) {
        self.wind_keep = None;
        self.set_pollen_wind(None);
    }

    /// Forgets every cached route.
    pub fn reset_cache(&mut self) {
        self.route_cache = RouteCache::default();
    }

    /// The Google Maps pins for a route's steps under the prepared fields, at most `limit` of them.
    pub fn waypoints(&self, steps: &[RouteStep], weights: &Weights, limit: usize) -> WaypointPlan {
        plan_waypoints(&self.network(), steps, weights, limit)
    }
}

impl Router {
    /// Rebuilds a route from its step codes (the edge, or -(edge + 1) walked b to a) under the
    /// prepared fields, summarized exactly as a search that found it; the cost is NaN, since only the
    /// search knows it. None when the codes don't chain from `start` to `dest`.
    pub fn rebuild(&self, start: &Snap, dest: &Snap, step_codes: &[i64]) -> Option<RouteResult> {
        rebuild_route(&self.network(), start, dest, step_codes)
    }
}

/// Which end of the route a drag moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragEnd {
    /// The start moves; the route is solved back from the fixed destination.
    Start,
    /// The destination moves; the route is solved on from the fixed start.
    Dest,
}

impl Router {
    /// Begins a drag of one end; the first move builds the solver.
    pub fn drag_start(&mut self, which: DragEnd) {
        self.drag_which = which;
        self.drag_solver = None;
    }

    /// Ends a drag, dropping its solver.
    pub fn drag_end(&mut self) {
        self.drag_solver = None;
    }

    /// The route with the dragged end at `moving`, resuming one search across the drag's frames.
    ///
    /// A start drag solves back from the destination with transit barred (a backward solve would
    /// ride trains in reverse), counting the sun back from `anchor_seconds`, the drawn route's
    /// arrival; the drop may ride.
    pub fn drag_move(
        &mut self,
        anchor: &Snap,
        moving: &Snap,
        weights: &Weights,
        anchor_seconds: f64,
    ) -> Option<RouteResult> {
        let network = Network {
            graph: &self.graph,
            fields: &self.fields,
        };
        let which = self.drag_which;
        let solver = self.drag_solver.get_or_insert_with(|| match which {
            DragEnd::Dest => RouteSolver::new(&network, anchor, weights, 0.0, 1.0),
            DragEnd::Start => RouteSolver::new(
                &network,
                anchor,
                &Weights {
                    allow_transit: false,
                    ..*weights
                },
                anchor_seconds,
                -1.0,
            ),
        });
        let solved = solver.solve_approx(&network, moving)?;
        if which == DragEnd::Dest {
            Some(solved)
        } else {
            let reversed = reverse_result(&network, &solved);
            // Re-timed forward, a boat may not sail this way at all, and a trip with no finite time is no route.
            reversed.travel_seconds.is_finite().then_some(reversed)
        }
    }
}
