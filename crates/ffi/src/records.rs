//! The core's requests and answers as UniFFI records, each made from the core's type or into it.

use scenic_core as engine;

/// A latitude and longitude in degrees.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct LatLng {
    /// Degrees north.
    pub lat: f64,
    /// Degrees east.
    pub lng: f64,
}

impl From<engine::LatLng> for LatLng {
    fn from(point: engine::LatLng) -> Self {
        Self {
            lat: point.lat,
            lng: point.lng,
        }
    }
}

impl From<LatLng> for engine::LatLng {
    fn from(point: LatLng) -> Self {
        Self {
            lat: point.lat,
            lng: point.lng,
        }
    }
}

/// A point placed on an edge; handed back unchanged in later requests.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct Snap {
    /// The edge it lies on.
    pub edge: u32,
    /// Meters along the edge's polyline from node a, scaled to its geodesic length.
    pub meters_from_a: f64,
    /// The projected point on the edge.
    pub point: LatLng,
    /// From the query point to the projected point.
    pub distance_meters: f64,
    /// The connected component of the edge's node a.
    pub component: u16,
}

impl From<engine::Snap> for Snap {
    fn from(snap: engine::Snap) -> Self {
        Self {
            edge: snap.edge as u32,
            meters_from_a: snap.meters_from_a,
            point: snap.point.into(),
            distance_meters: snap.distance_meters,
            component: snap.component,
        }
    }
}

impl From<Snap> for engine::Snap {
    fn from(snap: Snap) -> Self {
        Self {
            edge: snap.edge as usize,
            meters_from_a: snap.meters_from_a,
            point: snap.point.into(),
            distance_meters: snap.distance_meters,
            component: snap.component,
        }
    }
}

/// A trip's two ends, snapped into one connected component.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct SnapPair {
    /// Where the trip starts.
    pub start: Snap,
    /// Where it ends.
    pub dest: Snap,
}

/// A departure in the city's own time zone, as the app's calendar reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct LocalClock {
    /// The local year.
    pub year: i32,
    /// The local month, 1 to 12.
    pub month: u32,
    /// The local day of the month, 1 to 31.
    pub day: u32,
    /// Seconds since local midnight.
    pub seconds_of_day: u32,
    /// The same instant in milliseconds since the Unix epoch.
    pub epoch_ms: i64,
}

impl From<LocalClock> for engine::LocalClock {
    fn from(clock: LocalClock) -> Self {
        Self {
            year: clock.year,
            month: clock.month,
            day: clock.day,
            seconds_of_day: clock.seconds_of_day,
            epoch_ms: clock.epoch_ms,
        }
    }
}

/// The router's weights and switches for one request, as a lens sets them.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct Weights {
    /// Tree cover discount.
    pub tree: f64,
    /// Ferry crossing discount.
    pub ferry: f64,
    /// Landmark discount.
    pub landmark: f64,
    /// Public-art discount.
    pub art: f64,
    /// Road and rail nuisance penalty.
    pub highway: f64,
    /// Hill penalty on absolute grade.
    pub hill: f64,
    /// Nice-commercial-frontage discount.
    pub commercial: f64,
    /// Industrial-frontage penalty.
    pub industrial: f64,
    /// Historic-district discount.
    pub historic: f64,
    /// Over-water bridge discount.
    pub bridge: f64,
    /// Signed sun preference in [-1, 1]; positive prefers sun.
    pub shade: f64,
    /// Preference for cover overhead in the rain.
    pub shelter: f64,
    /// Signed preference for streets this device saw walked.
    pub familiar: f64,
    /// Tree pollen penalty.
    pub pollen: f64,
    /// Penalty on riding a train.
    pub transit: f64,
    /// Whether boats may be taken.
    pub allow_ferries: bool,
    /// Whether trains may be boarded.
    pub allow_transit: bool,
    /// False routes around scaffolding at a large per-meter penalty.
    pub allow_sheds: bool,
    /// False prices every crossing far above its time.
    pub allow_crossings: bool,
}

impl From<Weights> for engine::Weights {
    fn from(weights: Weights) -> Self {
        Self {
            tree: weights.tree,
            ferry: weights.ferry,
            landmark: weights.landmark,
            art: weights.art,
            highway: weights.highway,
            hill: weights.hill,
            commercial: weights.commercial,
            industrial: weights.industrial,
            historic: weights.historic,
            bridge: weights.bridge,
            shade: weights.shade,
            shelter: weights.shelter,
            familiar: weights.familiar,
            pollen: weights.pollen,
            transit: weights.transit,
            allow_ferries: weights.allow_ferries,
            allow_transit: weights.allow_transit,
            allow_sheds: weights.allow_sheds,
            allow_crossings: weights.allow_crossings,
        }
    }
}

impl From<engine::Weights> for Weights {
    fn from(weights: engine::Weights) -> Self {
        Self {
            tree: weights.tree,
            ferry: weights.ferry,
            landmark: weights.landmark,
            art: weights.art,
            highway: weights.highway,
            hill: weights.hill,
            commercial: weights.commercial,
            industrial: weights.industrial,
            historic: weights.historic,
            bridge: weights.bridge,
            shade: weights.shade,
            shelter: weights.shelter,
            familiar: weights.familiar,
            pollen: weights.pollen,
            transit: weights.transit,
            allow_ferries: weights.allow_ferries,
            allow_transit: weights.allow_transit,
            allow_sheds: weights.allow_sheds,
            allow_crossings: weights.allow_crossings,
        }
    }
}

/// The wind for one hour.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct Wind {
    /// Degrees clockwise from north it blows from.
    pub from_deg: f64,
    /// Meters per second.
    pub speed: f64,
}

impl From<engine::Wind> for Wind {
    fn from(wind: engine::Wind) -> Self {
        Self {
            from_deg: wind.from_deg,
            speed: wind.speed,
        }
    }
}

/// A weighted routing factor: every numeric field of [`Weights`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum Factor {
    /// Tree cover.
    Tree,
    /// Ferry crossings.
    Ferry,
    /// Landmarks.
    Landmark,
    /// Public art.
    Art,
    /// Road and rail nuisance.
    Highway,
    /// Hills.
    Hill,
    /// Nice commercial frontage.
    Commercial,
    /// Industrial frontage.
    Industrial,
    /// Historic districts.
    Historic,
    /// Bridges over water.
    Bridge,
    /// Sun and shade.
    Shade,
    /// Shelter from rain.
    Shelter,
    /// Streets this device saw walked.
    Familiar,
    /// Tree pollen.
    Pollen,
    /// Riding a train.
    Transit,
}

impl From<engine::Factor> for Factor {
    fn from(factor: engine::Factor) -> Self {
        match factor {
            engine::Factor::Tree => Self::Tree,
            engine::Factor::Ferry => Self::Ferry,
            engine::Factor::Landmark => Self::Landmark,
            engine::Factor::Art => Self::Art,
            engine::Factor::Highway => Self::Highway,
            engine::Factor::Hill => Self::Hill,
            engine::Factor::Commercial => Self::Commercial,
            engine::Factor::Industrial => Self::Industrial,
            engine::Factor::Historic => Self::Historic,
            engine::Factor::Bridge => Self::Bridge,
            engine::Factor::Shade => Self::Shade,
            engine::Factor::Shelter => Self::Shelter,
            engine::Factor::Familiar => Self::Familiar,
            engine::Factor::Pollen => Self::Pollen,
            engine::Factor::Transit => Self::Transit,
        }
    }
}

/// What an edge is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum EdgeKind {
    /// One side of a street.
    Sidewalk,
    /// A walk across a roadway.
    Crossing,
    /// A short join between two walking edges.
    Link,
    /// A footpath with no street.
    Path,
    /// A boat between two piers.
    Ferry,
    /// A walk into, out of or between stations.
    Access,
    /// Getting on a train: the platform wait.
    Board,
    /// A train between two stops.
    Ride,
}

impl From<engine::EdgeKind> for EdgeKind {
    fn from(kind: engine::EdgeKind) -> Self {
        match kind {
            engine::EdgeKind::Sidewalk => Self::Sidewalk,
            engine::EdgeKind::Crossing => Self::Crossing,
            engine::EdgeKind::Link => Self::Link,
            engine::EdgeKind::Path => Self::Path,
            engine::EdgeKind::Ferry => Self::Ferry,
            engine::EdgeKind::Access => Self::Access,
            engine::EdgeKind::Board => Self::Board,
            engine::EdgeKind::Ride => Self::Ride,
        }
    }
}

impl From<EdgeKind> for engine::EdgeKind {
    fn from(kind: EdgeKind) -> Self {
        match kind {
            EdgeKind::Sidewalk => Self::Sidewalk,
            EdgeKind::Crossing => Self::Crossing,
            EdgeKind::Link => Self::Link,
            EdgeKind::Path => Self::Path,
            EdgeKind::Ferry => Self::Ferry,
            EdgeKind::Access => Self::Access,
            EdgeKind::Board => Self::Board,
            EdgeKind::Ride => Self::Ride,
        }
    }
}

/// Which side of its street a sidewalk runs on, as stored (not flipped by travel).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum Side {
    /// The north side.
    North,
    /// The east side.
    East,
    /// The south side.
    South,
    /// The west side.
    West,
}

impl From<engine::Side> for Side {
    fn from(side: engine::Side) -> Self {
        match side {
            engine::Side::North => Self::North,
            engine::Side::East => Self::East,
            engine::Side::South => Self::South,
            engine::Side::West => Self::West,
        }
    }
}

impl From<Side> for engine::Side {
    fn from(side: Side) -> Self {
        match side {
            Side::North => Self::North,
            Side::East => Self::East,
            Side::South => Self::South,
            Side::West => Self::West,
        }
    }
}

/// One edge of a route.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct RouteStep {
    /// The edge.
    pub edge: u32,
    /// Whether it was traveled a to b.
    pub forward: bool,
    /// What the edge is.
    pub kind: EdgeKind,
    /// The stored side of a sidewalk, not flipped by travel; None for crossings, links and paths.
    pub side: Option<Side>,
    /// The edge's raw street name.
    pub name: Option<String>,
    /// The edge's tree cover, 0 to 1.
    pub cover: f64,
    /// Walked length; partial on the end edges.
    pub length_meters: f64,
}

impl From<engine::RouteStep> for RouteStep {
    fn from(step: engine::RouteStep) -> Self {
        Self {
            edge: step.edge as u32,
            forward: step.forward,
            kind: step.kind.into(),
            side: step.side.map(Side::from),
            name: step.name,
            cover: step.cover,
            length_meters: step.length_meters,
        }
    }
}

impl From<RouteStep> for engine::RouteStep {
    fn from(step: RouteStep) -> Self {
        Self {
            edge: step.edge as usize,
            forward: step.forward,
            kind: step.kind.into(),
            side: step.side.map(engine::Side::from),
            name: step.name,
            cover: step.cover,
            length_meters: step.length_meters,
        }
    }
}

/// Each attribute's seconds over a route; `shade` is the sunlit part, rides and boats count as
/// sheltered.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct RouteFactors {
    /// Under tree cover.
    pub tree: f64,
    /// In the sun (exposure, not shade).
    pub shade: f64,
    /// Passing landmarks.
    pub landmark: f64,
    /// Passing public art.
    pub art: f64,
    /// Beside roads and rail.
    pub highway: f64,
    /// On grades, as a share of the reference grade.
    pub hill: f64,
    /// Along nice commercial frontage.
    pub commercial: f64,
    /// Along industrial frontage.
    pub industrial: f64,
    /// In historic districts.
    pub historic: f64,
    /// Over open water on a bridge deck.
    pub bridge: f64,
    /// Under something overhead in the rain.
    pub shelter: f64,
    /// On the boat itself, the pier wait excluded.
    pub ferry: f64,
    /// The walk's pollen charge, as the cost prices it.
    pub pollen: f64,
}

impl From<engine::RouteFactors> for RouteFactors {
    fn from(factors: engine::RouteFactors) -> Self {
        Self {
            tree: factors.tree,
            shade: factors.shade,
            landmark: factors.landmark,
            art: factors.art,
            highway: factors.highway,
            hill: factors.hill,
            commercial: factors.commercial,
            industrial: factors.industrial,
            historic: factors.historic,
            bridge: factors.bridge,
            shelter: factors.shelter,
            ferry: factors.ferry,
            pollen: factors.pollen,
        }
    }
}

/// Attribute-seconds as the cost multiplier prices them, where the chip reads otherwise or not at
/// all.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct PricedSeconds {
    /// Signed, sun positive.
    pub shade: f64,
    /// The squared grade share.
    pub hill: f64,
    /// The familiarity discount attribute.
    pub familiar: f64,
}

impl From<engine::PricedSeconds> for PricedSeconds {
    fn from(priced: engine::PricedSeconds) -> Self {
        Self {
            shade: priced.shade,
            hill: priced.hill,
            familiar: priced.familiar,
        }
    }
}

/// A transit line, as the graph's side table carries it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TransitRoute {
    /// The bullet's text, such as "A".
    pub short_name: String,
    /// The line's full name.
    pub long_name: String,
    /// The feed's route id, which the display artifact joins on.
    pub id: String,
    /// The livery, as "#rrggbb".
    pub color: String,
    /// The bullet's text color, as "#rrggbb".
    pub text_color: String,
}

impl From<engine::TransitRoute> for TransitRoute {
    fn from(route: engine::TransitRoute) -> Self {
        Self {
            short_name: route.short_name,
            long_name: route.long_name,
            id: route.id,
            color: route.color,
            text_color: route.text_color,
        }
    }
}

/// One train ridden.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TransitLeg {
    /// The line.
    pub route: Option<TransitRoute>,
    /// The station boarded at.
    pub board_station: Option<String>,
    /// The station left at.
    pub alight_station: Option<String>,
    /// Stops ridden.
    pub stops: u32,
    /// The platform wait plus the boarding constant.
    pub wait_seconds: f64,
    /// Seconds aboard.
    pub ride_seconds: f64,
    /// The train caught, seconds from midnight of the departure day; None with no timetable.
    pub departure_seconds: Option<f64>,
}

impl From<engine::TransitLeg> for TransitLeg {
    fn from(leg: engine::TransitLeg) -> Self {
        Self {
            route: leg.route.map(TransitRoute::from),
            board_station: leg.board_station,
            alight_station: leg.alight_station,
            stops: leg.stops,
            wait_seconds: leg.wait_seconds,
            ride_seconds: leg.ride_seconds,
            departure_seconds: leg.departure_seconds,
        }
    }
}

/// One boat taken, which may cover several ferry steps of one line.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FerryLeg {
    /// The route's name.
    pub route: Option<String>,
    /// Seconds on the pier.
    pub wait_seconds: f64,
    /// Seconds aboard; with no timetable, the baked figure, which fuses in an average wait.
    pub crossing_seconds: f64,
    /// Trains ridden before this boat, which puts it in trip order beside them.
    pub rides_before: u32,
    /// The ferry steps this boat covers.
    pub hops: u32,
    /// The sailing caught, seconds from midnight; None with no timetable.
    pub departure_seconds: Option<f64>,
}

impl From<engine::FerryLeg> for FerryLeg {
    fn from(leg: engine::FerryLeg) -> Self {
        Self {
            route: leg.route,
            wait_seconds: leg.wait_seconds,
            crossing_seconds: leg.crossing_seconds,
            rides_before: leg.rides_before as u32,
            hops: leg.hops as u32,
            departure_seconds: leg.departure_seconds,
        }
    }
}

/// A route the search found, with everything a route card and its directions read.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct RouteResult {
    /// The stitched path's latitudes, end edges trimmed at the snaps.
    pub lats: Vec<f64>,
    /// The stitched path's longitudes.
    pub lngs: Vec<f64>,
    /// The steps from start to destination.
    pub steps: Vec<RouteStep>,
    /// The priced seconds the search minimized; NaN on a result rebuilt from steps.
    pub cost: f64,
    /// Total distance, walking plus ferry and ride spans.
    pub length_meters: f64,
    /// Walking distance alone.
    pub walk_meters: f64,
    /// The ETA: undiscounted seconds over the steps, each at the clock time it is reached.
    pub travel_seconds: f64,
    /// The platform waits plus every ride.
    pub transit_seconds: f64,
    /// The trains ridden.
    pub rides: Vec<TransitLeg>,
    /// The boats taken.
    pub ferries: Vec<FerryLeg>,
    /// Each scenic attribute's share of the trip's time.
    pub factors: RouteFactors,
    /// The walked share, familiarity-weighted.
    pub familiar: f64,
    /// The walked share under scaffolding.
    pub sheds: f64,
    /// Undivided attribute-seconds, which a card's absolute scenic score sums.
    pub factor_seconds: RouteFactors,
    /// Attribute-seconds as the cost prices them.
    pub priced_seconds: PricedSeconds,
    /// Where the route starts.
    pub start: Snap,
    /// Where it ends.
    pub dest: Snap,
}

impl From<engine::RouteResult> for RouteResult {
    fn from(result: engine::RouteResult) -> Self {
        Self {
            lats: result.lats,
            lngs: result.lngs,
            steps: result.steps.into_iter().map(RouteStep::from).collect(),
            cost: result.cost,
            length_meters: result.length_meters,
            walk_meters: result.walk_meters,
            travel_seconds: result.travel_seconds,
            transit_seconds: result.transit_seconds,
            rides: result.rides.into_iter().map(TransitLeg::from).collect(),
            ferries: result.ferries.into_iter().map(FerryLeg::from).collect(),
            factors: result.factors.into(),
            familiar: result.familiar,
            sheds: result.sheds,
            factor_seconds: result.factor_seconds.into(),
            priced_seconds: result.priced_seconds.into(),
            start: result.start.into(),
            dest: result.dest.into(),
        }
    }
}

/// A route request: one trip under one weight vector at one departure.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct RouteRequest {
    /// The departure.
    pub clock: LocalClock,
    /// The lens's weights and switches.
    pub weights: Weights,
    /// Where the trip starts.
    pub start: Snap,
    /// Where it ends.
    pub dest: Snap,
}

/// One frame of a drag: the held end, the end under the finger, and the drawn route's trip time.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct DragRequest {
    /// The departure.
    pub clock: LocalClock,
    /// The lens's weights and switches.
    pub weights: Weights,
    /// The end being held, which the drag's solver is rooted at.
    pub anchor: Snap,
    /// The end being moved.
    pub moving: Snap,
    /// 0 for a destination drag; for a start drag, the drawn route's trip time.
    pub anchor_seconds: f64,
}

/// Which end of the route a drag moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DragEnd {
    /// The start moves; the route is solved back from the fixed destination.
    Start,
    /// The destination moves; the route is solved on from the fixed start.
    Dest,
}

impl From<DragEnd> for engine::DragEnd {
    fn from(which: DragEnd) -> Self {
        match which {
            DragEnd::Start => Self::Start,
            DragEnd::Dest => Self::Dest,
        }
    }
}

/// The answer to a route request or a drag frame.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct RouteReply {
    /// The route, or None when nothing finite reaches the destination.
    pub result: Option<RouteResult>,
    /// False when the path matches the previous answer's route; a drag frame is always changed.
    pub changed: bool,
    /// The shade field was (re)built for this answer.
    pub shade_rebuilt: bool,
    /// The shade bake failed, so this departure carries no sun or shade bias.
    pub shade_lost: bool,
}

impl From<engine::RouteReply> for RouteReply {
    fn from(reply: engine::RouteReply) -> Self {
        Self {
            result: reply.result.map(RouteResult::from),
            changed: reply.changed,
            shade_rebuilt: reply.shade_rebuilt,
            shade_lost: reply.shade_lost,
        }
    }
}

/// What preparing a departure could not build; each leaves its field off, as the web does.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PrepareReport {
    /// Why the shed file was unusable, so shelter reads the canopy alone.
    pub sheds: Option<String>,
    /// Why the pollen inputs were unusable, so pollen prices nothing.
    pub pollen: Option<String>,
    /// Why the shade bake was missing or unusable, so this departure has no sun or shade bias.
    pub shade: Option<String>,
    /// A field was rebuilt, so weight brackets and any drag solver are stale.
    pub rebuilt: bool,
    /// The shade field was (re)built on this call.
    pub shade_rebuilt: bool,
    /// The lens rides trains the region has, but no subway timetable is installed, so this
    /// departure plans without them.
    pub transit_missing: bool,
}

impl From<engine::PrepareReport> for PrepareReport {
    fn from(report: engine::PrepareReport) -> Self {
        Self {
            sheds: report.sheds.map(|error| error.to_string()),
            pollen: report.pollen.map(|error| error.to_string()),
            shade: report.shade.map(|error| error.to_string()),
            rebuilt: report.rebuilt,
            shade_rebuilt: report.shade_rebuilt,
            transit_missing: report.transit_missing,
        }
    }
}

/// One card of a plan.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PlannedRoute {
    /// The route.
    pub result: RouteResult,
    /// The weighted seconds of scenery it walks, absolute rather than a share.
    pub scenic_score: f64,
    /// The factor it leads the other cards on, or None where nothing stands out.
    pub color_factor: Option<Factor>,
}

/// The card that carries the most of one factor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct FactorBest {
    /// The factor.
    pub factor: Factor,
    /// The card's index in [`PlanReply::routes`].
    pub route: u32,
}

/// The answer to a plan request: the cards and what the planner did to find them.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PlanReply {
    /// What the departure's prepare could not build.
    pub prepared: PrepareReport,
    /// The cards, best first.
    pub routes: Vec<PlannedRoute>,
    /// Per scored factor, in key order, the card that carries the most of it.
    pub best_by_factor: Vec<FactorBest>,
    /// Searches run, memoized repeats excluded.
    pub searches: u32,
}

impl From<engine::PlanReply> for PlanReply {
    fn from(reply: engine::PlanReply) -> Self {
        Self {
            prepared: reply.prepared.into(),
            routes: reply
                .plan
                .routes
                .into_iter()
                .map(|card| PlannedRoute {
                    result: card.result.into(),
                    scenic_score: card.scenic_score,
                    color_factor: card.color_factor.map(Factor::from),
                })
                .collect(),
            best_by_factor: reply
                .plan
                .best_by_factor
                .into_iter()
                .map(|(factor, route)| FactorBest {
                    factor: factor.into(),
                    route: route as u32,
                })
                .collect(),
            searches: reply.plan.searches as u32,
        }
    }
}

/// The Google Maps pins for one route and what they give up.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct WaypointPlan {
    /// The pinned points, in route order.
    pub waypoints: Vec<LatLng>,
    /// Effective seconds of scenic value the approximation gives up.
    pub lost_seconds: f64,
    /// Corners the choice was made over.
    pub candidate_count: u32,
    /// The route rides a train, so Google gets the ends in transit mode and no pins.
    pub rides: bool,
}

impl From<engine::WaypointPlan> for WaypointPlan {
    fn from(plan: engine::WaypointPlan) -> Self {
        Self {
            waypoints: plan
                .waypoints
                .into_iter()
                .map(|pin| LatLng {
                    lat: pin.lat,
                    lng: pin.lng,
                })
                .collect(),
            lost_seconds: plan.lost_seconds,
            candidate_count: plan.candidate_count as u32,
            rides: plan.rides,
        }
    }
}
