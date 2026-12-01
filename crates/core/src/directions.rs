//! Turn-by-turn directions for a route; a port of `web/src/routing/directions.ts`.
//!
//! Steps group into runs (one street and side, one crossing, one ride, one boat, one station walk),
//! and runs become maneuvers with their text assembled, street names prettified and the landmarks
//! and art passed spliced in.

use crate::graph::{EdgeKind, Graph, Side};
use crate::js::{js_integer, js_round, to_fixed};
use crate::pois::{PassedPoi, PoiKind};
use crate::search::{FerryLeg, RouteResult, RouteStep, TransitLeg, step_from};
use crate::snap::LatLng;
use crate::street_names::{is_js_whitespace, prettify_street_name};

const METERS_PER_MILE: f64 = 1609.344;
const METERS_PER_FOOT: f64 = 0.3048;
const FEET_ROUNDING: f64 = 50.0;
const UNLIVERIED_COLOR: &str = "#334155";
const UNLIVERIED_TEXT_COLOR: &str = "#ffffff";
const COMPASS_8: [&str; 8] = [
    "north",
    "northeast",
    "east",
    "southeast",
    "south",
    "southwest",
    "west",
    "northwest",
];

/// A wait under this many minutes is not worth a row: stepping aboard is not waiting.
pub const SHOWN_WAIT_MINUTES: f64 = 2.0;

/// What a maneuver tells the walker to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ManeuverKind {
    /// The first walk, or the first after a ride.
    Start,
    /// Walking on without a turn.
    Continue,
    /// A turn onto a street.
    Turn,
    /// A street crossing.
    Cross,
    /// A footpath.
    Path,
    /// A boat.
    Ferry,
    /// Boarding a train and riding it, however many stops that is.
    Transit,
    /// Standing on the pier or platform, just ahead of the ride it waits for.
    Wait,
    /// Stepping into, out of, or off at a station: the walks a ride is bracketed by.
    Station,
    /// The end of the route.
    Arrive,
    /// A landmark passed along the route.
    Landmark,
    /// A piece of public art passed along the route.
    Art,
}

impl ManeuverKind {
    /// The kind's word, as the TypeScript spells it.
    pub fn word(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Continue => "continue",
            Self::Turn => "turn",
            Self::Cross => "cross",
            Self::Path => "path",
            Self::Ferry => "ferry",
            Self::Transit => "transit",
            Self::Wait => "wait",
            Self::Station => "station",
            Self::Arrive => "arrive",
            Self::Landmark => "landmark",
            Self::Art => "art",
        }
    }
}

/// Which way a turn goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Turn {
    /// Between 60 and 150 degrees to the left.
    Left,
    /// Between 60 and 150 degrees to the right.
    Right,
    /// Between 25 and 60 degrees to the left.
    SlightLeft,
    /// Between 25 and 60 degrees to the right.
    SlightRight,
    /// More than 150 degrees either way.
    Around,
}

impl Turn {
    /// The turn's words: "left", "slight right", "around" and so on.
    pub fn word(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::SlightLeft => "slight left",
            Self::SlightRight => "slight right",
            Self::Around => "around",
        }
    }
}

/// What a station maneuver does there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StationAction {
    /// Walking in from the street.
    Enter,
    /// Walking out to the street.
    Exit,
    /// Stepping off a train.
    Alight,
    /// Stepping off a train to get straight back onto another.
    Change,
}

impl StationAction {
    /// The action's word: "enter", "exit", "alight" or "change".
    pub fn word(self) -> &'static str {
        match self {
            Self::Enter => "enter",
            Self::Exit => "exit",
            Self::Alight => "alight",
            Self::Change => "change",
        }
    }
}

/// How a station's way in is climbed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Door {
    /// A stair.
    Stair,
    /// A lift.
    Elevator,
}

impl Door {
    /// The door's word: "stair" or "elevator".
    pub fn word(self) -> &'static str {
        match self {
            Self::Stair => "stair",
            Self::Elevator => "elevator",
        }
    }
}

/// A transit line's bullet: its text and livery.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineBullet {
    /// The bullet's text, such as "A".
    pub short_name: String,
    /// The livery, as "#rrggbb".
    pub color: String,
    /// The bullet's text color, as "#rrggbb".
    pub text_color: String,
}

/// One row of the directions.
#[derive(Clone, Debug, PartialEq)]
pub struct Maneuver {
    /// What it tells the walker to do.
    pub kind: ManeuverKind,
    /// The assembled, prettified text, ready to render.
    pub text: String,
    /// The prettified street name, or a station, line or point of interest's name.
    pub name: Option<String>,
    /// The sidewalk's side.
    pub side: Option<Side>,
    /// Which way a turn goes.
    pub turn: Option<Turn>,
    /// Summed graph edge lengths this maneuver covers, not the drawn polyline's geodesic length.
    pub length_meters: f64,
    /// Summed lengths of the maneuvers before it.
    pub start_meters: f64,
    /// A ride's time or a wait's, shown where a walk shows its distance.
    pub duration_seconds: Option<f64>,
    /// A rail leg's stop count, which is what says how long it is.
    pub stops: Option<u32>,
    /// A rail leg's bullet.
    pub ride: Option<LineBullet>,
    /// What a station maneuver does there.
    pub station: Option<StationAction>,
    /// A station entry or exit's door; None on an alight, a change and a curbside stop.
    pub door: Option<Door>,
    /// The train caught, seconds from midnight of the departure day.
    pub departure_seconds: Option<f64>,
    /// Half-open indexes into the route's steps.
    pub step_range: (usize, usize),
    /// Where it starts.
    pub at: LatLng,
}

/// Choices for [`build_directions`].
#[derive(Clone, Copy, Debug, Default)]
pub struct DirectionsOptions<'a> {
    /// Folds a crossing between two walks of one street and side into the walk.
    pub collapse_linear_crossings: bool,
    /// The landmarks and art the route passes, from [`crate::passed_pois`].
    pub passed: &'a [PassedPoi],
}

/// Miles at one decimal from 0.1 mi up, else feet to the nearest 50, never below 50 for a real leg.
pub fn format_distance(meters: f64) -> String {
    let miles = meters / METERS_PER_MILE;
    if miles >= 0.1 {
        format!("{} mi", to_fixed(miles, 1))
    } else {
        let feet = js_round(meters / METERS_PER_FOOT / FEET_ROUNDING) * FEET_ROUNDING;
        format!("{} ft", js_integer(FEET_ROUNDING.max(feet)))
    }
}

/// Whole minutes, never below one.
pub fn duration_minutes(seconds: f64) -> f64 {
    1_f64.max(js_round(seconds / 60.0))
}

/// Seconds as "N min".
pub fn format_duration(seconds: f64) -> String {
    format!("{} min", js_integer(duration_minutes(seconds)))
}

/// What the wait adds to the ride's shown minutes, so a wait step and its ride sum to the minutes charged.
pub fn wait_minutes(wait_seconds: f64, ride_seconds: f64) -> f64 {
    duration_minutes(wait_seconds + ride_seconds) - duration_minutes(ride_seconds)
}

/// To the half minute, since a change is short enough that a whole one misstates it: "~1½ min".
pub fn format_change_time(seconds: f64) -> String {
    let halves = 1_f64.max(js_round(seconds / 30.0));
    let whole = (halves / 2.0).floor();
    format!(
        "~{}{} min",
        if whole > 0.0 {
            js_integer(whole)
        } else {
            String::new()
        },
        if halves % 2.0 == 1.0 { "½" } else { "" }
    )
}

// The platform's, unlike the rest of the core: directions are checked against the web's TypeScript
// directions, as JavaScriptCore computes them. Kept apart so LLVM can't fuse a sine and cosine of
// one angle into a sincos, which JSC never does. Each platform's libm may still differ from JSC's
// in the last bit, which moves a turn's word only for a bearing sitting on a threshold.
#[inline(never)]
fn sine(radians: f64) -> f64 {
    radians.sin()
}

#[inline(never)]
fn cosine(radians: f64) -> f64 {
    radians.cos()
}

// Over these short legs the spherical formula and a flat one agree well within a degree.
fn bearing(lat1: f64, lng1: f64, lat2: f64, lng2: f64) -> f64 {
    let to_radians = std::f64::consts::PI / 180.0;
    let delta_lng = (lng2 - lng1) * to_radians;
    let east = sine(delta_lng) * cosine(lat2 * to_radians);
    let north = cosine(lat1 * to_radians) * sine(lat2 * to_radians)
        - sine(lat1 * to_radians) * cosine(lat2 * to_radians) * cosine(delta_lng);
    (east.atan2(north) * (180.0 / std::f64::consts::PI) + 360.0) % 360.0
}

// In (-180, 180]; positive is clockwise (a right).
fn signed_turn(from: f64, to: f64) -> f64 {
    ((to - from + 540.0) % 360.0) - 180.0
}

fn compass8(degrees: f64) -> &'static str {
    COMPASS_8[(js_round(degrees / 45.0) % 8.0) as usize]
}

// Edge geometry is stored a -> b; a reverse step walks it b -> a.
fn step_travel_points(graph: &Graph, step: &RouteStep) -> (Vec<f64>, Vec<f64>) {
    let (mut lngs, mut lats) = graph.edge_path(step.edge);
    if !step.forward {
        lngs.reverse();
        lats.reverse();
    }
    (lngs, lats)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RunKind {
    Sidewalk,
    Crossing,
    Path,
    Ferry,
    Transit,
    Station,
}

impl RunKind {
    fn of_walk(kind: EdgeKind) -> Option<Self> {
        match kind {
            EdgeKind::Sidewalk => Some(Self::Sidewalk),
            EdgeKind::Crossing => Some(Self::Crossing),
            EdgeKind::Path => Some(Self::Path),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RunStation {
    Enter,
    Exit,
    Alight,
}

#[derive(Clone, Debug)]
struct Run {
    kind: RunKind,
    // Raw, unprettified.
    name: Option<String>,
    side: Option<Side>,
    step_start: usize,
    step_end: usize,
    length_meters: f64,
    // Summed ride or crossing seconds; 0 for walking runs.
    duration_seconds: f64,
    // A ferry run's route display name (its first edge's).
    ferry_route: Option<String>,
    // A ferry run's destination terminal (its final edge's).
    ferry_dest: Option<String>,
    // None with no timetable loaded, where the baked figure is an average wait, not a departure.
    ferry_departure: Option<f64>,
    transit_route: Option<String>,
    transit_livery: Option<(String, String)>,
    transit_toward: Option<String>,
    transit_stops: u32,
    transit_departure: Option<f64>,
    // Not part of the ride's duration: the pier wait, or the platform wait plus the boarding constant.
    wait_seconds: f64,
    station: Option<String>,
    station_action: Option<RunStation>,
    station_surface: bool,
    station_elevator: bool,
    door_name: Option<String>,
    door_side: Option<Side>,
    // An alight's walk on to another station of its complex; None for a change on one platform set.
    change_to: Option<String>,
    change_meters: f64,
    change_seconds: f64,
    lngs: Vec<f64>,
    lats: Vec<f64>,
}

impl Run {
    fn new(kind: RunKind, step_index: usize, length_meters: f64) -> Self {
        Self {
            kind,
            name: None,
            side: None,
            step_start: step_index,
            step_end: step_index + 1,
            length_meters,
            duration_seconds: 0.0,
            ferry_route: None,
            ferry_dest: None,
            ferry_departure: None,
            transit_route: None,
            transit_livery: None,
            transit_toward: None,
            transit_stops: 0,
            transit_departure: None,
            wait_seconds: 0.0,
            station: None,
            station_action: None,
            station_surface: false,
            station_elevator: false,
            door_name: None,
            door_side: None,
            change_to: None,
            change_meters: 0.0,
            change_seconds: 0.0,
            lngs: Vec::new(),
            lats: Vec::new(),
        }
    }

    fn append_points(&mut self, (lngs, lats): (Vec<f64>, Vec<f64>)) {
        let skip_first = !self.lngs.is_empty();
        for (index, (lng, lat)) in lngs.into_iter().zip(lats).enumerate() {
            if skip_first && index == 0 {
                continue;
            }
            self.lngs.push(lng);
            self.lats.push(lat);
        }
    }

    fn first_bearing(&self) -> Option<f64> {
        let (lngs, lats) = (&self.lngs, &self.lats);
        (1..lngs.len())
            .find(|&index| lngs[index] != lngs[0] || lats[index] != lats[0])
            .map(|index| bearing(lats[0], lngs[0], lats[index], lngs[index]))
    }

    fn last_bearing(&self) -> Option<f64> {
        let (lngs, lats) = (&self.lngs, &self.lats);
        let end = lngs.len().checked_sub(1)?;
        (0..end)
            .rev()
            .find(|&index| lngs[index] != lngs[end] || lats[index] != lats[end])
            .map(|index| bearing(lats[index], lngs[index], lats[end], lngs[end]))
    }

    fn chord_bearing(&self) -> Option<f64> {
        let (lngs, lats) = (&self.lngs, &self.lats);
        match lngs.len().checked_sub(1) {
            Some(end) if end >= 1 => Some(bearing(lats[0], lngs[0], lats[end], lngs[end])),
            _ => self.first_bearing(),
        }
    }

    fn start(&self) -> LatLng {
        LatLng {
            lat: self.lats[0],
            lng: self.lngs[0],
        }
    }

    fn end(&self) -> LatLng {
        let end = self.lngs.len() - 1;
        LatLng {
            lat: self.lats[end],
            lng: self.lngs[end],
        }
    }

    fn same_key(&self, step: &RouteStep) -> bool {
        if RunKind::of_walk(step.kind) != Some(self.kind) {
            false
        } else if step.kind == EdgeKind::Sidewalk {
            self.name == step.name && self.side == step.side
        } else {
            // Crossings and paths merge on name alone (a divided road is one "Cross ...").
            self.name == step.name
        }
    }
}

// JavaScript's truthiness of a string: null and "" are both false.
fn truthy(text: Option<&str>) -> Option<&str> {
    text.filter(|text| !text.is_empty())
}

// Node b when traveled a -> b, else node a.
fn ferry_dest_name(graph: &Graph, step: &RouteStep) -> Option<String> {
    graph
        .ferry_endpoint_names(step.edge)
        .map(|(name_a, name_b)| {
            if step.forward {
                name_b.clone()
            } else {
                name_a.clone()
            }
        })
}

// Seconds run from midnight of the departure day, so a boat after midnight reads past 86400.
fn format_departure(seconds: f64) -> String {
    let minutes = js_round(seconds / 60.0) % 1440.0;
    let hour = (minutes / 60.0).floor();
    let period = if hour >= 12.0 { "PM" } else { "AM" };
    let display = if hour % 12.0 == 0.0 {
        12.0
    } else {
        hour % 12.0
    };
    format!(
        "{}:{:0>2} {period}",
        js_integer(display),
        js_integer(minutes % 60.0)
    )
}

// Matches /\s+<suffix>$/i: the suffix, ASCII case aside, after at least one space; strips both.
fn strip_spaced_suffix<'a>(name: &'a str, suffix: &str) -> &'a str {
    let Some(split) = name.len().checked_sub(suffix.len()) else {
        return name;
    };
    let matches = name
        .get(split..)
        .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix));
    if !matches {
        return name;
    }
    let head = &name[..split];
    let kept = head.trim_end_matches(is_js_whitespace);
    if kept.len() == head.len() { name } else { kept }
}

// "St. George Ferry Terminal" -> "St. George", while "Wall St/Pier 11" is left alone.
fn strip_terminal_suffix(name: &str) -> String {
    strip_spaced_suffix(strip_spaced_suffix(name, "Ferry Terminal"), "Ferry").to_owned()
}

fn ends_with_ferry(route: &str) -> bool {
    let suffix = "ferry";
    route.len() >= suffix.len()
        && route
            .get(route.len() - suffix.len()..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
}

// Link steps are silent: their length is absorbed into the run they touch.
fn build_runs(
    graph: &Graph,
    steps: &[RouteStep],
    rides: &[TransitLeg],
    ferries: &[FerryLeg],
) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    let mut current: Option<Run> = None;
    let mut pending_link_meters = 0.0;
    // Which of the route's rail legs the next board step is.
    let mut leg_index = 0;
    // Which of its boats the next unclaimed ferry step boards.
    let mut boat_index = 0;
    // Ferry steps the open boat's run still covers.
    let mut hops_left: i64 = 0;
    for (index, step) in steps.iter().enumerate() {
        // From the recorded leg, since the page has no timetable and would answer Infinity.
        let leg = if step.kind == EdgeKind::Board {
            rides.get(leg_index)
        } else {
            None
        };
        match step.kind {
            EdgeKind::Ferry => {
                runs.extend(current.take());
                let points = step_travel_points(graph, step);
                match runs.last_mut() {
                    Some(last) if last.kind == RunKind::Ferry && hops_left > 0 => {
                        hops_left -= 1;
                        last.length_meters += step.length_meters;
                        last.step_end = index + 1;
                        last.ferry_dest = ferry_dest_name(graph, step);
                        last.append_points(points);
                    }
                    _ => {
                        // From the route's own leg, as a train's is, so the rows and the card read one source.
                        let boat = ferries.get(boat_index);
                        boat_index += 1;
                        hops_left = boat.map_or(1, |boat| boat.hops as i64) - 1;
                        let mut run = Run::new(RunKind::Ferry, index, step.length_meters);
                        // The crossing, or with no timetable the baked figure, which has an average wait in it.
                        run.duration_seconds = boat.map_or_else(
                            || graph.duration_seconds(step.edge),
                            |boat| boat.crossing_seconds,
                        );
                        run.ferry_route = match boat {
                            Some(boat) => boat.route.clone(),
                            None => graph.name(step.edge).map(str::to_owned),
                        };
                        run.ferry_dest = ferry_dest_name(graph, step);
                        run.ferry_departure = boat.and_then(|boat| boat.departure_seconds);
                        run.wait_seconds = boat.map_or(0.0, |boat| boat.wait_seconds);
                        run.append_points(points);
                        runs.push(run);
                    }
                }
            }
            // A walker boards once, so every ride edge extends the board's run.
            EdgeKind::Board => {
                leg_index += 1;
                runs.extend(current.take());
                let platform = if step.forward {
                    graph.node_b(step.edge)
                } else {
                    graph.node_a(step.edge)
                };
                let route = graph.route_of(step.edge);
                let mut run = Run::new(RunKind::Transit, index, step.length_meters);
                run.transit_route = route.map(|route| route.short_name.clone());
                run.transit_livery =
                    route.map(|route| (route.color.clone(), route.text_color.clone()));
                run.transit_toward = graph.pattern_terminus(platform).map(str::to_owned);
                run.transit_departure = leg.and_then(|leg| leg.departure_seconds);
                run.wait_seconds = leg.map_or(0.0, |leg| leg.wait_seconds);
                run.append_points(step_travel_points(graph, step));
                runs.push(run);
            }
            EdgeKind::Ride => {
                // Staying aboard between two stops is nothing a reader does: no stop, no distance, no time.
                if graph.is_stay_aboard(step.edge) {
                    continue;
                }
                if let Some(open) = runs.last_mut()
                    && open.kind == RunKind::Transit
                {
                    open.length_meters += step.length_meters;
                    open.duration_seconds += graph.duration_seconds(step.edge);
                    open.transit_stops += 1;
                    open.step_end = index + 1;
                    open.append_points(step_travel_points(graph, step));
                }
            }
            EdgeKind::Access => {
                runs.extend(current.take());
                let from = step_from(graph, step);
                let to = graph.other_end(step.edge, from);
                // Told apart by their ends; only a station node has a name, which splits the last two.
                let from_station = graph.station_name(from);
                let to_station = graph.station_name(to);
                let action = if graph.is_platform(from) {
                    Some(RunStation::Alight)
                } else if from_station.is_none() {
                    Some(RunStation::Enter)
                } else if to_station.is_none() {
                    Some(RunStation::Exit)
                } else {
                    None
                };
                let Some(action) = action else {
                    // A change: the preceding alight says "Change at ...", and a walk to another
                    // station of the complex joins it.
                    if graph.is_station_transfer(step.edge)
                        && let Some(alight) = runs.last_mut()
                        && alight.kind == RunKind::Station
                        && alight.station_action == Some(RunStation::Alight)
                    {
                        alight.change_to = to_station.map(str::to_owned);
                        alight.change_meters += step.length_meters;
                        alight.change_seconds += graph.duration_seconds(step.edge);
                        alight.length_meters += step.length_meters;
                        alight.step_end = index + 1;
                        alight.append_points(step_travel_points(graph, step));
                    }
                    continue;
                };
                let door = graph.door_street(step.edge);
                let mut run = Run::new(RunKind::Station, index, step.length_meters);
                run.station = if action == RunStation::Exit {
                    from_station
                } else {
                    to_station
                }
                .map(str::to_owned);
                run.station_action = Some(action);
                run.station_surface = graph.is_surface_stop(step.edge);
                run.station_elevator = graph.is_elevator_door(step.edge);
                run.door_name = door.map(|door| door.street.clone());
                run.door_side = door.and_then(|door| door.side);
                run.append_points(step_travel_points(graph, step));
                runs.push(run);
            }
            EdgeKind::Link => match current.as_mut() {
                Some(open) => open.length_meters += step.length_meters,
                None => pending_link_meters += step.length_meters,
            },
            EdgeKind::Sidewalk | EdgeKind::Crossing | EdgeKind::Path => match current.as_mut() {
                Some(open) if open.same_key(step) => {
                    open.length_meters += step.length_meters;
                    open.step_end = index + 1;
                    open.append_points(step_travel_points(graph, step));
                }
                _ => {
                    runs.extend(current.take());
                    let kind = RunKind::of_walk(step.kind).unwrap_or(RunKind::Path);
                    let mut run = Run::new(kind, index, step.length_meters + pending_link_meters);
                    run.name = step.name.clone();
                    run.side = step.side;
                    pending_link_meters = 0.0;
                    run.append_points(step_travel_points(graph, step));
                    current = Some(run);
                }
            },
        }
    }
    runs.extend(current);
    runs
}

// "the west side of 5th Avenue" / "5th Avenue" / "the west side" / None, from a side and a name.
fn descriptor(side: Option<Side>, pretty_name: Option<&str>) -> Option<String> {
    match (side, truthy(pretty_name)) {
        (Some(side), Some(name)) => Some(format!("the {} side of {name}", side.word())),
        (None, Some(name)) => Some(name.to_owned()),
        (Some(side), None) => Some(format!("the {} side", side.word())),
        (None, None) => None,
    }
}

// Linear when the walks either side share street and side, so it carries no action.
fn crossing_is_linear(runs: &[Run], index: usize) -> bool {
    let (Some(before), Some(after)) = (
        index.checked_sub(1).and_then(|before| runs.get(before)),
        runs.get(index + 1),
    ) else {
        return false;
    };
    before.kind == RunKind::Sidewalk
        && after.kind == RunKind::Sidewalk
        && before.name == after.name
        && before.side == after.side
}

fn classify_turn(delta: f64) -> (Option<Turn>, &'static str) {
    let magnitude = delta.abs();
    let right = delta > 0.0;
    if magnitude < 25.0 {
        (None, "Continue")
    } else if magnitude <= 60.0 {
        if right {
            (Some(Turn::SlightRight), "Slight right")
        } else {
            (Some(Turn::SlightLeft), "Slight left")
        }
    } else if magnitude <= 150.0 {
        if right {
            (Some(Turn::Right), "Turn right")
        } else {
            (Some(Turn::Left), "Turn left")
        }
    } else {
        (Some(Turn::Around), "Turn around")
    }
}

// A maneuver of no particular kind yet, with every optional part empty and no start placed.
fn plain(kind: ManeuverKind, text: String, run: &Run) -> Maneuver {
    Maneuver {
        kind,
        text,
        name: None,
        side: None,
        turn: None,
        length_meters: run.length_meters,
        start_meters: 0.0,
        duration_seconds: None,
        stops: None,
        ride: None,
        station: None,
        door: None,
        departure_seconds: None,
        step_range: (run.step_start, run.step_end),
        at: run.start(),
    }
}

// A collapsed crossing folds its length into a row already pushed, so starts wait until the list is final.
fn place_maneuvers(maneuvers: &mut [Maneuver]) {
    let mut running = 0.0;
    for maneuver in maneuvers {
        maneuver.start_meters = running;
        running += maneuver.length_meters;
    }
}

fn wait_maneuver(run: &Run, awaited: &str) -> Option<Maneuver> {
    let minutes = wait_minutes(run.wait_seconds, run.duration_seconds);
    if minutes < SHOWN_WAIT_MINUTES {
        None
    } else {
        Some(Maneuver {
            length_meters: 0.0,
            duration_seconds: Some(minutes * 60.0),
            step_range: (run.step_start, run.step_start),
            ..plain(ManeuverKind::Wait, format!("Wait for the {awaited}"), run)
        })
    }
}

fn poi_maneuver(poi: &PassedPoi, start_meters: f64) -> Maneuver {
    Maneuver {
        kind: match poi.kind {
            PoiKind::Landmark => ManeuverKind::Landmark,
            PoiKind::Art => ManeuverKind::Art,
        },
        text: format!("Pass {}", poi.name),
        name: Some(poi.name.clone()),
        side: None,
        turn: None,
        length_meters: 0.0,
        start_meters,
        duration_seconds: None,
        stops: None,
        ride: None,
        station: None,
        door: None,
        departure_seconds: None,
        step_range: (poi.step_index, poi.step_index),
        at: poi.at,
    }
}

// Identical names within a maneuver collapse to the first.
fn interleave_pois(maneuvers: Vec<Maneuver>, passed: &[PassedPoi]) -> Vec<Maneuver> {
    if passed.is_empty() {
        return maneuvers;
    }
    let mut following: Vec<Vec<&PassedPoi>> = vec![Vec::new(); maneuvers.len()];
    for poi in passed {
        let host = maneuvers
            .iter()
            .take_while(|maneuver| maneuver.step_range.0 <= poi.step_index)
            .count()
            .saturating_sub(1);
        if let Some(bucket) = following.get_mut(host) {
            bucket.push(poi);
        }
    }
    let mut merged = Vec::with_capacity(maneuvers.len() + passed.len());
    for (index, host) in maneuvers.iter().enumerate() {
        merged.push(host.clone());
        let bucket = &mut following[index];
        if bucket.is_empty() {
            continue;
        }
        // Navigation stops at the first start past the walker, so a POI outside its host's span freezes it.
        let lowest = host.start_meters;
        let highest = maneuvers
            .get(index + 1)
            .map_or(host.start_meters + host.length_meters, |next| {
                next.start_meters
            });
        bucket.sort_by(|left, right| {
            let difference = left.along_meters - right.along_meters;
            if difference < 0.0 {
                std::cmp::Ordering::Less
            } else if difference > 0.0 {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        });
        let mut seen: Vec<&str> = Vec::new();
        for poi in bucket.iter() {
            if seen.contains(&poi.name.as_str()) {
                continue;
            }
            seen.push(&poi.name);
            merged.push(poi_maneuver(poi, highest.min(lowest.max(poi.along_meters))));
        }
    }
    merged
}

fn ferry_maneuvers(run: &Run, maneuvers: &mut Vec<Maneuver>) {
    let dest = run.ferry_dest.as_deref().map(strip_terminal_suffix);
    let named = truthy(run.ferry_route.as_deref()).zip(truthy(dest.as_deref()));
    let boat = match named {
        Some((route, _)) => {
            let at = run.ferry_departure.map_or_else(String::new, |departure| {
                format!("{} ", format_departure(departure))
            });
            if ends_with_ferry(route) {
                format!("{at}{route}")
            } else {
                format!("{at}{route} ferry")
            }
        }
        None => "ferry".to_owned(),
    };
    maneuvers.extend(wait_maneuver(run, &boat));
    let text = match named {
        Some((_, dest)) => format!("Take the {boat} to {dest}"),
        None => "Take the ferry".to_owned(),
    };
    maneuvers.push(Maneuver {
        duration_seconds: Some(run.duration_seconds),
        ..plain(ManeuverKind::Ferry, text, run)
    });
}

fn transit_maneuvers(run: &Run, maneuvers: &mut Vec<Maneuver>) {
    let line = run.transit_route.as_deref();
    let stops = run.transit_stops;
    let count = format!("{stops} stop{}", if stops == 1 { "" } else { "s" });
    let at = run.transit_departure.map_or_else(String::new, |departure| {
        format!(" at {}", format_departure(departure))
    });
    let train = match truthy(line) {
        Some(line) => {
            let toward = truthy(run.transit_toward.as_deref())
                .map_or_else(String::new, |toward| format!(" toward {toward}"));
            format!("{line}{at}{toward}")
        }
        None => format!("train{at}"),
    };
    // The line alone, since the ride's row just below says when and where to.
    maneuvers.extend(wait_maneuver(run, truthy(line).unwrap_or("train")));
    let (color, text_color) = run.transit_livery.clone().unwrap_or_else(|| {
        (
            UNLIVERIED_COLOR.to_owned(),
            UNLIVERIED_TEXT_COLOR.to_owned(),
        )
    });
    maneuvers.push(Maneuver {
        name: line.map(str::to_owned),
        duration_seconds: Some(run.duration_seconds),
        stops: Some(stops),
        departure_seconds: run.transit_departure,
        ride: Some(LineBullet {
            short_name: line.unwrap_or_default().to_owned(),
            color,
            text_color,
        }),
        ..plain(
            ManeuverKind::Transit,
            format!("Take the {train} ({count})"),
            run,
        )
    });
}

fn station_maneuver(runs: &[Run], run_index: usize) -> Maneuver {
    let run = &runs[run_index];
    let place = run.station.as_deref();
    let next_transit = runs
        .get(run_index + 1)
        .filter(|next| next.kind == RunKind::Transit);
    let changing = run.station_action == Some(RunStation::Alight) && next_transit.is_some();
    // A tram stop is gone to and left, not entered and exited; the alight reads the same either way.
    let stop = run.station_surface;
    // Which stair you take settles which platform you reach, so the door is named by its street.
    let door_name = truthy(run.door_name.as_deref()).map(prettify_street_name);
    let door = if run.station_elevator {
        Door::Elevator
    } else {
        Door::Stair
    };
    let through = match &door_name {
        None => String::new(),
        Some(name) => format!(
            " by the {} on {}",
            door.word(),
            // A name that prettifies to nothing has no descriptor, which the template writes as "null".
            descriptor(run.door_side, Some(name)).unwrap_or_else(|| "null".to_owned())
        ),
    };
    let next_line = next_transit.and_then(|next| truthy(next.transit_route.as_deref()));
    let onward = match run.change_to.as_deref() {
        Some(change_to) if Some(change_to) != place => format!(" at {change_to}"),
        _ => String::new(),
    };
    let walk = if run.change_to.is_none() {
        String::new()
    } else {
        format!(
            " ({}, {})",
            format_distance(run.change_meters),
            format_change_time(run.change_seconds)
        )
    };
    let text = if changing {
        let for_line = next_line.map_or_else(String::new, |line| format!(" for the {line}"));
        format!(
            "Change at {}{for_line}{onward}{walk}",
            place.unwrap_or("the station")
        )
    } else {
        match run.station_action {
            Some(RunStation::Alight) => format!("Get off at {}", place.unwrap_or("your stop")),
            Some(RunStation::Enter) if stop => {
                format!("Go to the {} stop", place.unwrap_or("stop"))
            }
            Some(RunStation::Enter) => {
                format!("Enter {}{through}", place.unwrap_or("the station"))
            }
            Some(RunStation::Exit) | None if stop => {
                format!("Leave the {} stop", place.unwrap_or("stop"))
            }
            Some(RunStation::Exit) | None => {
                format!("Exit {}{through}", place.unwrap_or("the station"))
            }
        }
    };
    let action = if changing {
        StationAction::Change
    } else {
        match run.station_action {
            Some(RunStation::Exit) => StationAction::Exit,
            Some(RunStation::Alight) => StationAction::Alight,
            Some(RunStation::Enter) | None => StationAction::Enter,
        }
    };
    let shows_door = !(changing || stop || run.station_action == Some(RunStation::Alight));
    Maneuver {
        name: place.map(str::to_owned),
        station: Some(action),
        door: shows_door.then_some(door),
        ..plain(ManeuverKind::Station, text, run)
    }
}

/// Builds a route's directions: one maneuver per street, crossing, path, ride, boat and station
/// walk, then an arrival, with the passed landmarks and art spliced in after the maneuver they fall
/// in.
///
/// Link steps are silent, their length absorbed into the run they touch. A turn is measured from
/// the last walk before it, so a crossing between two streets doesn't reset it, and a ride or boat
/// starts a fresh "Walk ...". With [`DirectionsOptions::collapse_linear_crossings`], a crossing
/// with the same street and side on both ends folds into the walk instead of a "Cross ..." row.
/// A route with no steps has no maneuvers at all.
///
/// ```no_run
/// # fn example(router: &scenic_core::Router, route: &scenic_core::RouteResult) {
/// use scenic_core::{DirectionsOptions, build_directions};
/// let rows = build_directions(router.graph(), route, DirectionsOptions::default());
/// for row in rows {
///     println!("{}", row.text);
/// }
/// # }
/// ```
pub fn build_directions(
    graph: &Graph,
    result: &RouteResult,
    options: DirectionsOptions,
) -> Vec<Maneuver> {
    let runs = build_runs(graph, &result.steps, &result.rides, &result.ferries);
    let mut maneuvers: Vec<Maneuver> = Vec::new();
    let Some(final_run) = runs.last() else {
        return maneuvers;
    };

    // A crossing does not update this, so a turn after one is measured from the walk before it.
    let mut last_walk: Option<usize> = None;
    // The index in `maneuvers` of the crossing a suppressed run folds into.
    let mut last_cross_index: Option<usize> = None;
    let mut walk_maneuver_index: Option<usize> = None;

    for (run_index, run) in runs.iter().enumerate() {
        let pretty_name = truthy(run.name.as_deref()).map(prettify_street_name);

        match run.kind {
            RunKind::Ferry | RunKind::Transit | RunKind::Station => {
                match run.kind {
                    RunKind::Ferry => ferry_maneuvers(run, &mut maneuvers),
                    RunKind::Transit => transit_maneuvers(run, &mut maneuvers),
                    _ => maneuvers.push(station_maneuver(&runs, run_index)),
                }
                last_walk = None;
                walk_maneuver_index = None;
                last_cross_index = None;
                continue;
            }
            RunKind::Crossing => {
                if options.collapse_linear_crossings && crossing_is_linear(&runs, run_index) {
                    if let Some(walk) = walk_maneuver_index.map(|index| &mut maneuvers[index]) {
                        walk.length_meters += run.length_meters;
                        walk.step_range.1 = run.step_end;
                    }
                    continue;
                }
                maneuvers.push(Maneuver {
                    name: pretty_name.clone(),
                    ..plain(
                        ManeuverKind::Cross,
                        format!("Cross {}", pretty_name.as_deref().unwrap_or("the street")),
                        run,
                    )
                });
                last_cross_index = Some(maneuvers.len() - 1);
                continue;
            }
            RunKind::Sidewalk | RunKind::Path => {}
        }

        let Some(previous) = last_walk.map(|index| &runs[index]) else {
            let phrase = descriptor(run.side, pretty_name.as_deref())
                .map_or_else(String::new, |phrase| format!(" on {phrase}"));
            let text = match run.chord_bearing() {
                None => format!("Walk{phrase}"),
                Some(degrees) => format!("Walk {}{phrase}", compass8(degrees)),
            };
            maneuvers.push(Maneuver {
                name: pretty_name,
                side: run.side,
                ..plain(ManeuverKind::Start, text, run)
            });
            last_walk = Some(run_index);
            walk_maneuver_index = Some(maneuvers.len() - 1);
            continue;
        };
        let continues_walk =
            run.kind == RunKind::Sidewalk && run.name == previous.name && run.side == previous.side;

        if continues_walk
            && last_cross_index.is_some()
            && last_cross_index == maneuvers.len().checked_sub(1)
        {
            let last = maneuvers.len() - 1;
            let crossing = &mut maneuvers[last];
            crossing.length_meters += run.length_meters;
            crossing.step_range.1 = run.step_end;
            last_walk = Some(run_index);
            continue;
        }

        if options.collapse_linear_crossings
            && continues_walk
            && let Some(walk_index) = walk_maneuver_index
        {
            let walk = &mut maneuvers[walk_index];
            walk.length_meters += run.length_meters;
            walk.step_range.1 = run.step_end;
            last_walk = Some(run_index);
            continue;
        }

        if run.kind == RunKind::Path {
            maneuvers.push(Maneuver {
                name: pretty_name.clone(),
                ..plain(
                    ManeuverKind::Path,
                    format!("Follow {}", pretty_name.as_deref().unwrap_or("the path")),
                    run,
                )
            });
            last_walk = Some(run_index);
            walk_maneuver_index = Some(maneuvers.len() - 1);
            continue;
        }

        let delta = match (previous.last_bearing(), run.first_bearing()) {
            (Some(from), Some(to)) => signed_turn(from, to),
            _ => 0.0,
        };
        let (turn, word) = classify_turn(delta);
        let connector = if turn.is_none() { "on" } else { "onto" };
        let phrase = descriptor(run.side, pretty_name.as_deref())
            .map_or_else(String::new, |phrase| format!(" {connector} {phrase}"));
        let kind = if turn.is_none() {
            ManeuverKind::Continue
        } else {
            ManeuverKind::Turn
        };
        maneuvers.push(Maneuver {
            name: pretty_name,
            side: run.side,
            turn,
            ..plain(kind, format!("{word}{phrase}"), run)
        });
        last_walk = Some(run_index);
        walk_maneuver_index = Some(maneuvers.len() - 1);
    }

    let last_walk = last_walk.map(|index| &runs[index]);
    let arrive_name = last_walk
        .and_then(|walk| truthy(walk.name.as_deref()))
        .map(prettify_street_name);
    let arrive_side = last_walk.and_then(|walk| walk.side);
    let arrive_phrase = last_walk
        .and_then(|walk| descriptor(walk.side, arrive_name.as_deref()))
        .map_or_else(String::new, |phrase| format!(" — on {phrase}"));
    let step_count = result.steps.len();
    maneuvers.push(Maneuver {
        name: arrive_name,
        side: arrive_side,
        length_meters: 0.0,
        step_range: (step_count, step_count),
        at: final_run.end(),
        ..plain(
            ManeuverKind::Arrive,
            format!("Arrive{arrive_phrase}"),
            final_run,
        )
    });

    place_maneuvers(&mut maneuvers);
    interleave_pois(maneuvers, options.passed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_numbers_as_the_web_does() {
        assert_eq!(format_distance(10.0), "50 ft");
        assert_eq!(format_distance(100.0), "350 ft");
        assert_eq!(format_distance(160.9344), "0.1 mi");
        assert_eq!(format_change_time(10.0), "~½ min");
        assert_eq!(format_change_time(90.0), "~1½ min");
        assert_eq!(format_change_time(120.0), "~2 min");
        assert_eq!(format_departure(64_425.0), "5:54 PM");
        assert_eq!(format_departure(30.0), "12:01 AM");
        assert_eq!(format_duration(29.0), "1 min");
    }

    #[test]
    fn strips_terminal_suffixes() {
        assert_eq!(
            strip_terminal_suffix("St. George Ferry Terminal"),
            "St. George"
        );
        assert_eq!(strip_terminal_suffix("Wall St/Pier 11"), "Wall St/Pier 11");
        assert_eq!(strip_terminal_suffix("Rockaway  ferry"), "Rockaway");
        assert_eq!(strip_terminal_suffix("Ferry"), "Ferry");
        assert!(ends_with_ferry("NYC Ferry"));
    }
}
