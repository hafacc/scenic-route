//! The worker's objects in and out, shaped like the TS types in web/src/routing/.

use js_sys::{Float64Array, Object, Reflect};
use scenic_core::{
    CityConfig, EdgeKind, FerryLeg, LatLng, LocalClock, PlanReply, PrepareReport, RouteFactors,
    RouteFields, RouteReply, RouteResult, RouteStep, Side, Snap, TransitLeg, WaypointPlan, Wind,
};
use serde::{Deserialize, Serialize};
use wasm_bindgen::{JsError, JsValue};

#[derive(Clone, Copy, Deserialize, Serialize)]
pub struct Point {
    lat: f64,
    lng: f64,
}

/// A city's entry in web/src/cities.ts, the parts the core reads.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigWire {
    center: Point,
    #[serde(default)]
    evergreen: bool,
    max_ferry_wait_seconds: Option<f64>,
    max_transit_wait_seconds: Option<f64>,
}

impl From<ConfigWire> for CityConfig {
    fn from(config: ConfigWire) -> Self {
        Self {
            center: (config.center.lat, config.center.lng),
            evergreen: config.evergreen,
            max_ferry_wait_seconds: config.max_ferry_wait_seconds,
            max_transit_wait_seconds: config.max_transit_wait_seconds,
        }
    }
}

/// The departure as the city's wall clock reads it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClockWire {
    year: i32,
    month: u32,
    day: u32,
    seconds_of_day: u32,
    epoch_ms: f64,
}

impl From<ClockWire> for LocalClock {
    fn from(clock: ClockWire) -> Self {
        Self {
            year: clock.year,
            month: clock.month,
            day: clock.day,
            seconds_of_day: clock.seconds_of_day,
            epoch_ms: clock.epoch_ms as i64,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapWire {
    edge: usize,
    meters_from_a: f64,
    point: Point,
    distance_meters: f64,
    component: u16,
}

impl From<SnapWire> for Snap {
    fn from(snap: SnapWire) -> Self {
        Self {
            edge: snap.edge,
            meters_from_a: snap.meters_from_a,
            point: LatLng {
                lat: snap.point.lat,
                lng: snap.point.lng,
            },
            distance_meters: snap.distance_meters,
            component: snap.component,
        }
    }
}

impl From<&Snap> for SnapWire {
    fn from(snap: &Snap) -> Self {
        Self {
            edge: snap.edge,
            meters_from_a: snap.meters_from_a,
            point: Point {
                lat: snap.point.lat,
                lng: snap.point.lng,
            },
            distance_meters: snap.distance_meters,
            component: snap.component,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindWire {
    from_deg: f64,
    speed: f64,
}

impl From<WindWire> for Wind {
    fn from(wind: WindWire) -> Self {
        Self {
            from_deg: wind.from_deg,
            speed: wind.speed,
        }
    }
}

const KINDS: [(EdgeKind, &str); 8] = [
    (EdgeKind::Sidewalk, "sidewalk"),
    (EdgeKind::Crossing, "crossing"),
    (EdgeKind::Link, "link"),
    (EdgeKind::Path, "path"),
    (EdgeKind::Ferry, "ferry"),
    (EdgeKind::Access, "access"),
    (EdgeKind::Board, "board"),
    (EdgeKind::Ride, "ride"),
];

const SIDES: [(Side, &str); 4] = [
    (Side::North, "north"),
    (Side::East, "east"),
    (Side::South, "south"),
    (Side::West, "west"),
];

fn kind_label(kind: EdgeKind) -> &'static str {
    KINDS
        .iter()
        .find(|(known, _)| *known == kind)
        .map_or("sidewalk", |(_, label)| label)
}

fn side_label(side: Side) -> &'static str {
    SIDES
        .iter()
        .find(|(known, _)| *known == side)
        .map_or("north", |(_, label)| label)
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepWire {
    edge: usize,
    forward: bool,
    kind: String,
    side: Option<String>,
    name: Option<String>,
    cover: f64,
    length_meters: f64,
}

impl TryFrom<StepWire> for RouteStep {
    type Error = JsError;

    fn try_from(step: StepWire) -> Result<Self, JsError> {
        let kind = KINDS
            .iter()
            .find(|(_, label)| *label == step.kind)
            .map(|(kind, _)| *kind)
            .ok_or_else(|| JsError::new(&format!("no edge kind {}", step.kind)))?;
        let side = match step.side {
            None => None,
            Some(side) => Some(
                SIDES
                    .iter()
                    .find(|(_, label)| *label == side)
                    .map(|(side, _)| *side)
                    .ok_or_else(|| JsError::new(&format!("no side {side}")))?,
            ),
        };
        Ok(Self {
            edge: step.edge,
            forward: step.forward,
            kind,
            side,
            name: step.name,
            cover: step.cover,
            length_meters: step.length_meters,
        })
    }
}

impl From<&RouteStep> for StepWire {
    fn from(step: &RouteStep) -> Self {
        Self {
            edge: step.edge,
            forward: step.forward,
            kind: kind_label(step.kind).to_owned(),
            side: step.side.map(|side| side_label(side).to_owned()),
            name: step.name.clone(),
            cover: step.cover,
            length_meters: step.length_meters,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TransitRouteWire<'a> {
    short_name: &'a str,
    long_name: &'a str,
    id: &'a str,
    color: &'a str,
    text_color: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TransitLegWire<'a> {
    route: Option<TransitRouteWire<'a>>,
    board_station: Option<&'a str>,
    alight_station: Option<&'a str>,
    stops: u32,
    wait_seconds: f64,
    ride_seconds: f64,
    departure_seconds: Option<f64>,
}

impl<'a> From<&'a TransitLeg> for TransitLegWire<'a> {
    fn from(leg: &'a TransitLeg) -> Self {
        Self {
            route: leg.route.as_ref().map(|route| TransitRouteWire {
                short_name: &route.short_name,
                long_name: &route.long_name,
                id: &route.id,
                color: &route.color,
                text_color: &route.text_color,
            }),
            board_station: leg.board_station.as_deref(),
            alight_station: leg.alight_station.as_deref(),
            stops: leg.stops,
            wait_seconds: leg.wait_seconds,
            ride_seconds: leg.ride_seconds,
            departure_seconds: leg.departure_seconds,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FerryLegWire<'a> {
    route: Option<&'a str>,
    wait_seconds: f64,
    crossing_seconds: f64,
    rides_before: usize,
    hops: usize,
    departure_seconds: Option<f64>,
}

impl<'a> From<&'a FerryLeg> for FerryLegWire<'a> {
    fn from(leg: &'a FerryLeg) -> Self {
        Self {
            route: leg.route.as_deref(),
            wait_seconds: leg.wait_seconds,
            crossing_seconds: leg.crossing_seconds,
            rides_before: leg.rides_before,
            hops: leg.hops,
            departure_seconds: leg.departure_seconds,
        }
    }
}

#[derive(Serialize)]
struct FactorsWire {
    tree: f64,
    shade: f64,
    landmark: f64,
    art: f64,
    highway: f64,
    hill: f64,
    commercial: f64,
    industrial: f64,
    historic: f64,
    bridge: f64,
    shelter: f64,
    ferry: f64,
    pollen: f64,
}

impl From<&RouteFactors> for FactorsWire {
    fn from(factors: &RouteFactors) -> Self {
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

#[derive(Serialize)]
struct PricedWire {
    shade: f64,
    hill: f64,
    familiar: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ResultWire<'a> {
    steps: Vec<StepWire>,
    cost: f64,
    length_meters: f64,
    walk_meters: f64,
    travel_seconds: f64,
    transit_seconds: f64,
    rides: Vec<TransitLegWire<'a>>,
    ferries: Vec<FerryLegWire<'a>>,
    factors: FactorsWire,
    familiar: f64,
    sheds: f64,
    factor_seconds: FactorsWire,
    priced_seconds: PricedWire,
    start: SnapWire,
    dest: SnapWire,
}

fn to_js(value: &impl Serialize) -> Result<JsValue, JsError> {
    value
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map_err(|error| JsError::new(&error.to_string()))
}

fn set(target: &JsValue, key: &str, value: &JsValue) -> Result<(), JsError> {
    Reflect::set(target, &JsValue::from_str(key), value)
        .map(|_| ())
        .map_err(|_| JsError::new(&format!("could not set {key}")))
}

/// A route as the TS `RouteResult`, with its path as `Float64Array`s and the priced `cost`.
pub fn route_result(result: &RouteResult) -> Result<JsValue, JsError> {
    let object = to_js(&ResultWire {
        steps: result.steps.iter().map(StepWire::from).collect(),
        cost: result.cost,
        length_meters: result.length_meters,
        walk_meters: result.walk_meters,
        travel_seconds: result.travel_seconds,
        transit_seconds: result.transit_seconds,
        rides: result.rides.iter().map(TransitLegWire::from).collect(),
        ferries: result.ferries.iter().map(FerryLegWire::from).collect(),
        factors: FactorsWire::from(&result.factors),
        familiar: result.familiar,
        sheds: result.sheds,
        factor_seconds: FactorsWire::from(&result.factor_seconds),
        priced_seconds: PricedWire {
            shade: result.priced_seconds.shade,
            hill: result.priced_seconds.hill,
            familiar: result.priced_seconds.familiar,
        },
        start: SnapWire::from(&result.start),
        dest: SnapWire::from(&result.dest),
    })?;
    let path = Object::new();
    set(&path, "lats", &Float64Array::from(&result.lats[..]))?;
    set(&path, "lngs", &Float64Array::from(&result.lngs[..]))?;
    set(&object, "path", &path)?;
    Ok(object)
}

fn optional_route(result: Option<&RouteResult>) -> Result<JsValue, JsError> {
    result.map_or(Ok(JsValue::NULL), route_result)
}

/// The worker's answer to a route request or drag frame.
pub fn route_reply(reply: &RouteReply) -> Result<JsValue, JsError> {
    let object: JsValue = Object::new().into();
    set(&object, "result", &optional_route(reply.result.as_ref())?)?;
    set(&object, "changed", &reply.changed.into())?;
    set(&object, "shadeRebuilt", &reply.shade_rebuilt.into())?;
    set(&object, "shadeLost", &reply.shade_lost.into())?;
    Ok(object)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WindStatsWire {
    near_edges: usize,
    tiles_fetched: usize,
    plans: usize,
}

/// A plan as the TS `PlanReply`: the cards, the best card per factor, whether the subway timetable
/// was missing, and the wind lean's stats.
pub fn plan_reply(reply: &PlanReply) -> Result<JsValue, JsError> {
    let routes = js_sys::Array::new();
    for route in &reply.plan.routes {
        let card: JsValue = Object::new().into();
        set(&card, "result", &route_result(&route.result)?)?;
        set(&card, "scenicScore", &route.scenic_score.into())?;
        let color = route
            .color_factor
            .map_or(JsValue::NULL, |factor| factor.key().into());
        set(&card, "colorFactor", &color)?;
        routes.push(&card);
    }
    let best: JsValue = Object::new().into();
    for (factor, card) in &reply.plan.best_by_factor {
        set(&best, factor.key(), &(*card as f64).into())?;
    }
    let object: JsValue = Object::new().into();
    set(&object, "routes", &routes)?;
    set(&object, "bestByFactor", &best)?;
    set(&object, "searches", &(reply.plan.searches as f64).into())?;
    set(&object, "superseded", &false.into())?;
    set(
        &object,
        "transitMissing",
        &reply.prepared.transit_missing.into(),
    )?;
    if let Some(wind) = reply.wind {
        let stats = to_js(&WindStatsWire {
            near_edges: wind.near_edges,
            tiles_fetched: wind.tiles_fetched,
            plans: wind.plans,
        })?;
        set(&object, "wind", &stats)?;
    }
    Ok(object)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WaypointPlanWire {
    waypoints: Vec<Point>,
    lost_seconds: f64,
    candidate_count: usize,
    rides: bool,
}

/// Google Maps pins as the TS `WaypointPlan`.
pub fn waypoint_plan(plan: &WaypointPlan) -> Result<JsValue, JsError> {
    to_js(&WaypointPlanWire {
        waypoints: plan
            .waypoints
            .iter()
            .map(|waypoint| Point {
                lat: waypoint.lat,
                lng: waypoint.lng,
            })
            .collect(),
        lost_seconds: plan.lost_seconds,
        candidate_count: plan.candidate_count,
        rides: plan.rides,
    })
}

#[derive(Serialize)]
struct FieldsWire {
    ferries: bool,
    pollen: bool,
    shade: bool,
    sheds: bool,
    transit: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PrepareWire {
    rebuilt: bool,
    shade_rebuilt: bool,
    shade_lost: bool,
    fields: FieldsWire,
}

/// What a prepare rebuilt and which of the departure's fields are in place.
pub fn prepare_report(report: &PrepareReport, fields: &RouteFields) -> Result<JsValue, JsError> {
    to_js(&PrepareWire {
        rebuilt: report.rebuilt,
        shade_rebuilt: report.shade_rebuilt,
        shade_lost: report.shade.is_some(),
        fields: FieldsWire {
            ferries: fields.ferries.is_some(),
            pollen: fields.pollen.is_some(),
            shade: fields.shade.is_some(),
            sheds: fields.sheds.is_some(),
            transit: fields.transit.is_some(),
        },
    })
}
