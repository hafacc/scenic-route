//! Ferries and trains: the timetable decoders, the pier and platform prices, admissibility with the
//! ferry and transit credits, and station doors; ported from the web's ferry-cost, transit-cost,
//! sole-crossing, station-doors, ferry-schedule, transit-schedule and schedule-days tests.

use crate::calendar::{LocalClock, days_from_civil};
use crate::cost::{
    BOARDING_SECONDS, DEFAULT_MAX_FERRY_WAIT_SECONDS, DEFAULT_MAX_TRANSIT_WAIT_SECONDS, Network,
    RouteFields, Weights, transit_multiplier,
};
use crate::directions::{
    DirectionsOptions, Door, Maneuver, ManeuverKind, StationAction, build_directions,
    format_change_time,
};
use crate::ferry::FerrySchedule;
use crate::graph::{
    DoorStreet, ELEVATOR_FLAG, ENTRY_ONLY_FLAG, EXIT_ONLY_FLAG, EdgeKind, Graph, STAY_ABOARD_FLAG,
    Side, TRANSFER_FLAG,
};
use crate::route_drawing::{DrawMode, DrawStep, build_drawing};
use crate::schedule::{ServiceCalendar, ServiceException, services_on};
use crate::search::{RouteResult, SearchLabels, find_route, network_meters_to};
use crate::shade::{SCHEDULE_BUCKETS, ShadeField};
use crate::snap::{LatLng, Snap, haversine_meters};
use crate::test_graph::{
    self, BoardSpec, DoorSpec, EdgeSpec, GraphSpec, KIND_ACCESS, KIND_BOARD, KIND_CROSSING,
    KIND_FERRY, KIND_RIDE, KIND_SIDEWALK, NAME_NONE, NodeSpec, RouteSpec,
};
use crate::transit::{Departure, TransitSchedule, TransitTimetable};
use crate::walk::WALK_METERS_PER_SECOND;
use crate::wash::Theme;

const HOUR: u32 = 3600;
const EXCEPTION_ADDED: u8 = 1;
const EXCEPTION_REMOVED: u8 = 2;
const EVERY_DAY: u8 = 0x7f;
const WEEKDAYS: u8 = 0b001_1111;
const WEEKEND: u8 = 0b110_0000;
const MAX_TRANSIT_WEIGHT: f64 = 3.0;

fn all_allowed() -> Weights {
    Weights {
        allow_ferries: true,
        allow_transit: true,
        allow_sheds: true,
        allow_crossings: true,
        ..Weights::default()
    }
}

fn ferry_weights(tree: f64, ferry: f64, allow_ferries: bool) -> Weights {
    Weights {
        tree,
        ferry,
        allow_ferries,
        ..all_allowed()
    }
}

fn fields_with(
    ferries: Option<crate::ferry::FerryTimetable>,
    transit: Option<TransitTimetable>,
) -> RouteFields {
    RouteFields {
        ferries,
        transit,
        max_ferry_wait_seconds: DEFAULT_MAX_FERRY_WAIT_SECONDS,
        max_transit_wait_seconds: DEFAULT_MAX_TRANSIT_WAIT_SECONDS,
        ..RouteFields::default()
    }
}

fn clock_on(year: i32, month: u32, day: u32, seconds_of_day: u32) -> LocalClock {
    LocalClock {
        year,
        month,
        day,
        seconds_of_day,
        epoch_ms: days_from_civil(year, month, day) * 86_400_000 + i64::from(seconds_of_day) * 1000,
    }
}

fn search(
    graph: &Graph,
    fields: &RouteFields,
    start: &Snap,
    dest: &Snap,
    weights: &Weights,
) -> Option<RouteResult> {
    let network = Network { graph, fields };
    let mut labels = SearchLabels::new(graph.node_count());
    find_route(&network, start, dest, weights, &mut labels, None)
}

fn search_with_network_meters(
    graph: &Graph,
    fields: &RouteFields,
    start: &Snap,
    dest: &Snap,
    weights: &Weights,
) -> Option<RouteResult> {
    let network = Network { graph, fields };
    let meters = network_meters_to(graph, dest, f64::INFINITY);
    let mut labels = SearchLabels::new(graph.node_count());
    find_route(&network, start, dest, weights, &mut labels, Some(&meters))
}

fn node_point(graph: &Graph, node: usize) -> LatLng {
    LatLng {
        lat: graph.node_lat(node),
        lng: graph.node_lng(node),
    }
}

// Coincides with the node, as a real snap index would offer only a walking edge.
fn snap_at_node(graph: &Graph, node: usize, walk_edge: usize) -> Snap {
    Snap {
        edge: walk_edge,
        meters_from_a: if graph.node_a(walk_edge) == node {
            0.0
        } else {
            graph.length(walk_edge)
        },
        point: node_point(graph, node),
        distance_meters: 0.0,
        component: 0,
    }
}

fn snap_along(graph: &Graph, edge: usize, fraction: f64) -> Snap {
    let from = node_point(graph, graph.node_a(edge));
    let to = node_point(graph, graph.node_b(edge));
    Snap {
        edge,
        meters_from_a: graph.length(edge) * fraction,
        point: LatLng {
            lat: from.lat + (to.lat - from.lat) * fraction,
            lng: from.lng + (to.lng - from.lng) * fraction,
        },
        distance_meters: 0.0,
        component: 0,
    }
}

fn walk_per_meter(
    network: &Network,
    edge: usize,
    forward: bool,
    weights: &Weights,
    elapsed: f64,
) -> f64 {
    let graph = network.graph;
    network.edge_multiplier(edge, weights, elapsed) * graph.walk_seconds(edge, forward)
        / graph.length(edge)
}

// Heuristic 0 and no early exit, carrying the clock as the search does.
fn dijkstra_cost(network: &Network, start: &Snap, dest: &Snap, weights: &Weights) -> f64 {
    let graph = network.graph;
    let node_count = graph.node_count();
    let mut distance = vec![f64::INFINITY; node_count];
    let mut elapsed = vec![0.0; node_count];
    let mut settled = vec![false; node_count];
    let start_length = graph.length(start.edge);
    for (node, forward, meters) in [
        (graph.node_a(start.edge), false, start.meters_from_a),
        (
            graph.node_b(start.edge),
            true,
            start_length - start.meters_from_a,
        ),
    ] {
        distance[node] = meters * walk_per_meter(network, start.edge, forward, weights, 0.0);
        elapsed[node] = meters * graph.walk_seconds(start.edge, forward) / start_length;
    }
    while let Some(node) = (0..node_count)
        .filter(|&node| !settled[node] && distance[node].is_finite())
        .min_by(|&left, &right| distance[left].total_cmp(&distance[right]))
    {
        settled[node] = true;
        for edge in graph.neighbors(node) {
            let neighbor = graph.other_end(edge, node);
            let priced = network.edge_seconds(edge, weights, elapsed[node], node);
            if distance[node] + priced.effective < distance[neighbor] {
                distance[neighbor] = distance[node] + priced.effective;
                elapsed[neighbor] = elapsed[node] + priced.raw;
            }
        }
    }
    let dest_a = graph.node_a(dest.edge);
    let dest_b = graph.node_b(dest.edge);
    let dest_length = graph.length(dest.edge);
    let through_a = distance[dest_a]
        + dest.meters_from_a * walk_per_meter(network, dest.edge, true, weights, elapsed[dest_a]);
    let through_b = distance[dest_b]
        + (dest_length - dest.meters_from_a)
            * walk_per_meter(network, dest.edge, false, weights, elapsed[dest_b]);
    through_a.min(through_b)
}

fn has_kind(route: &RouteResult, kind: EdgeKind) -> bool {
    route.steps.iter().any(|step| step.kind == kind)
}

fn count_kind(route: &RouteResult, kind: EdgeKind) -> usize {
    route.steps.iter().filter(|step| step.kind == kind).count()
}

fn write_varint(out: &mut Vec<u8>, mut value: u32) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn write_calendar(out: &mut Vec<u8>, services: &[(u8, u32, u32)], exceptions: &[(u32, u16, u8)]) {
    for &(mask, start_day, end_day) in services {
        out.extend(start_day.to_le_bytes());
        out.extend(end_day.to_le_bytes());
        out.extend([mask, 0, 0, 0]);
    }
    for &(day, service, kind) in exceptions {
        out.extend(day.to_le_bytes());
        out.extend(service.to_le_bytes());
        out.extend([kind, 0]);
    }
}

/// A train lane: its pattern, its service and its (start, end, headway) bands.
type LaneSpec<'a> = (u16, u16, &'a [(u32, u32, u32)]);

// One TSCH record, as the daily job writes it: patterns are (lane id, stop offsets).
fn transit_record(
    services: &[(u8, u32, u32)],
    exceptions: &[(u32, u16, u8)],
    patterns: &[(u32, &[u32])],
    lanes: &[LaneSpec],
) -> Vec<u8> {
    let mut band_blob = Vec::new();
    let mut lane_table = Vec::new();
    for &(pattern, service, bands) in lanes {
        lane_table.extend(pattern.to_le_bytes());
        lane_table.extend(service.to_le_bytes());
        lane_table.extend((bands.len() as u16).to_le_bytes());
        lane_table.extend([0, 0]);
        lane_table.extend((band_blob.len() as u32).to_le_bytes());
        let mut previous = 0;
        for &(start, end, headway) in bands {
            write_varint(&mut band_blob, start - previous);
            write_varint(&mut band_blob, end - start);
            write_varint(&mut band_blob, headway);
            previous = start;
        }
    }
    let mut offset_blob = Vec::new();
    let mut pattern_table = Vec::new();
    for &(lane_id, offsets) in patterns {
        pattern_table.extend(lane_id.to_le_bytes());
        pattern_table.extend((offsets.len() as u16).to_le_bytes());
        pattern_table.extend([0, 0]);
        pattern_table.extend((offset_blob.len() as u32).to_le_bytes());
        let mut previous = 0;
        for &offset in offsets {
            write_varint(&mut offset_blob, offset - previous);
            previous = offset;
        }
    }
    let mut body = Vec::new();
    write_calendar(&mut body, services, exceptions);
    body.extend(pattern_table);
    body.extend(lane_table);
    let band_bytes = band_blob.len();
    body.extend(band_blob);
    let offset_bytes = offset_blob.len();
    body.extend(offset_blob);
    let mut bytes = b"TSCH".to_vec();
    bytes.extend([1, 0, 0, 0]);
    for field in [
        20_200_101,
        0,
        services.len(),
        exceptions.len(),
        patterns.len(),
        lanes.len(),
        band_bytes,
        offset_bytes,
        44 + body.len(),
    ] {
        bytes.extend((field as u32).to_le_bytes());
    }
    bytes.extend(body);
    bytes
}

fn transit_timetable(record: &[u8], clock: &LocalClock) -> TransitTimetable {
    TransitSchedule::from_bytes(record, None)
        .expect("the record decodes")
        .timetable(clock)
        .expect("the record covers the day")
}

/// A ferry lane: its two pier names and its (departure, crossing) sailings.
type FerryLaneSpec<'a> = (&'a str, &'a str, &'a [(u32, u32)]);

// One FSCH record on one service, every lane on one named route.
fn ferry_record(mask: u8, route: &str, lanes: &[FerryLaneSpec]) -> Vec<u8> {
    fn name_id<'a>(name: &'a str, names: &mut Vec<&'a str>) -> u16 {
        let found = names.iter().position(|known| *known == name);
        found.unwrap_or_else(|| {
            names.push(name);
            names.len() - 1
        }) as u16
    }
    let mut names: Vec<&str> = vec![route];
    let mut lane_table = Vec::new();
    let mut departures = Vec::new();
    for &(from, to, sailings) in lanes {
        lane_table.extend(name_id(from, &mut names).to_le_bytes());
        lane_table.extend(name_id(to, &mut names).to_le_bytes());
        lane_table.extend(0_u16.to_le_bytes());
        lane_table.extend(0_u16.to_le_bytes());
        lane_table.extend((sailings.len() as u16).to_le_bytes());
        lane_table.extend([0, 0]);
        lane_table.extend((departures.len() as u32).to_le_bytes());
        let mut previous = 0;
        for &(at, crossing) in sailings {
            write_varint(&mut departures, at - previous);
            write_varint(&mut departures, crossing);
            previous = at;
        }
    }
    let mut body = Vec::new();
    write_calendar(&mut body, &[(mask, 20_260_101, 20_271_231)], &[]);
    body.extend(lane_table);
    let departure_bytes = departures.len();
    body.extend(departures);
    let name_table_offset = 40 + body.len();
    body.extend((names.len() as u32).to_le_bytes());
    let mut cursor = 0_u32;
    for name in &names {
        body.extend(cursor.to_le_bytes());
        cursor += name.len() as u32;
    }
    body.extend(cursor.to_le_bytes());
    for name in &names {
        body.extend(name.as_bytes());
    }
    let mut bytes = b"FSCH".to_vec();
    bytes.extend([1, 0, 0, 0]);
    for field in [
        20_260_101,
        0,
        1,
        0,
        lanes.len(),
        departure_bytes,
        name_table_offset,
        40 + body.len(),
    ] {
        bytes.extend((field as u32).to_le_bytes());
    }
    bytes.extend(body);
    bytes
}

fn clock_seconds(hours: u32, minutes: u32) -> u32 {
    hours * HOUR + minutes * 60
}

#[test]
fn a_day_inside_the_range_reads_its_own_calendars_and_exceptions() {
    let services = muni_services();
    assert_eq!(services_on(&services, &[], 20_260_821), [0].into());
    assert_eq!(services_on(&services, &[], 20_260_822), [1].into());
    let holiday = [
        exception(20_260_821, 0, EXCEPTION_REMOVED),
        exception(20_260_821, 1, EXCEPTION_ADDED),
    ];
    assert_eq!(services_on(&services, &holiday, 20_260_821), [1].into());
}

fn calendar(mask: u8, start_day: u32, end_day: u32) -> ServiceCalendar {
    ServiceCalendar {
        mask,
        start_day,
        end_day,
    }
}

fn exception(day: u32, service: usize, kind: u8) -> ServiceException {
    ServiceException { day, service, kind }
}

// Calendars running to Friday 2026-08-28, the shape of the cached Muni feed.
fn muni_services() -> Vec<ServiceCalendar> {
    vec![
        calendar(WEEKDAYS, 20_260_601, 20_260_828),
        calendar(WEEKEND, 20_260_601, 20_260_828),
    ]
}

#[test]
fn a_day_past_every_calendar_runs_its_weekdays_ordinary_service() {
    let services = muni_services();
    assert_eq!(services_on(&services, &[], 20_260_904), [0].into());
    assert_eq!(services_on(&services, &[], 20_260_905), [1].into());
    assert_eq!(services_on(&services, &[], 20_261_225), [0].into());
}

#[test]
fn a_day_before_every_calendar_runs_nothing() {
    assert!(services_on(&muni_services(), &[], 20_260_501).is_empty());
}

#[test]
fn a_holiday_on_the_last_covered_weekday_is_outvoted() {
    let holiday = [
        exception(20_260_828, 0, EXCEPTION_REMOVED),
        exception(20_260_828, 1, EXCEPTION_ADDED),
    ];
    assert_eq!(
        services_on(&muni_services(), &holiday, 20_260_828),
        [1].into()
    );
    assert_eq!(
        services_on(&muni_services(), &holiday, 20_260_904),
        [0].into()
    );
}

#[test]
fn a_calendar_row_for_two_special_weeks_is_outvoted() {
    let services = [
        calendar(WEEKDAYS, 20_260_601, 20_260_828),
        calendar(0b001_0000, 20_260_821, 20_260_828),
    ];
    assert_eq!(services_on(&services, &[], 20_260_828), [0, 1].into());
    assert_eq!(services_on(&services, &[], 20_260_904), [0].into());
}

#[test]
fn a_service_written_only_as_calendar_dates_rides_the_vote() {
    // SFMTA cancels the weekday row every weekday and adds an unscheduled id.
    let services = [
        calendar(WEEKDAYS, 20_260_601, 20_260_828),
        calendar(0, 0, 0),
    ];
    let fridays = [
        20_260_724, 20_260_731, 20_260_807, 20_260_814, 20_260_821, 20_260_828,
    ];
    let exceptions: Vec<ServiceException> = fridays
        .into_iter()
        .flat_map(|day| {
            [
                exception(day, 0, EXCEPTION_REMOVED),
                exception(day, 1, EXCEPTION_ADDED),
            ]
        })
        .collect();
    assert_eq!(services_on(&services, &exceptions, 20_260_904), [1].into());
}

#[test]
fn a_range_shorter_than_the_vote_still_answers_and_ties_go_recent() {
    let services = [calendar(WEEKDAYS, 20_260_817, 20_260_828)];
    assert_eq!(services_on(&services, &[], 20_260_904), [0].into());
    let holiday = [exception(20_260_828, 0, EXCEPTION_REMOVED)];
    assert!(services_on(&services, &holiday, 20_260_904).is_empty());
}

#[test]
fn staggered_calendars_vote_over_the_latest_end() {
    let staggered = [
        calendar(WEEKDAYS, 20_260_601, 20_260_814),
        calendar(WEEKDAYS, 20_260_601, 20_260_828),
    ];
    // The retired calendar covers four of the last six Fridays.
    assert_eq!(services_on(&staggered, &[], 20_260_904), [0, 1].into());
}

#[test]
fn a_stale_service_falls_back_beside_a_live_one() {
    let mixed = [
        calendar(WEEKDAYS, 20_260_601, 20_270_108),
        calendar(WEEKDAYS, 20_260_601, 20_260_828),
        calendar(WEEKEND, 20_260_601, 20_270_109),
    ];
    assert_eq!(services_on(&mixed, &[], 20_260_904), [0, 1].into());
    assert_eq!(services_on(&mixed, &[], 20_260_905), [2].into());
    let holidays = [
        exception(20_260_828, 1, EXCEPTION_REMOVED),
        exception(20_260_904, 0, EXCEPTION_REMOVED),
    ];
    assert_eq!(services_on(&mixed, &holidays, 20_260_904), [1].into());
}

const TRUNK_LANE: u32 = 0x1111_0001;
const BRANCH_LANE: u32 = 0x1111_0002;
const SHUTTLE_LANE: u32 = 0x1111_0003;
const ONE_OFF_LANE: u32 = 0x1111_0004;
const UNRUN_LANE: u32 = 0xdead_beef;
const TRUNK_OFFSETS: [u32; 4] = [0, 120, 300, 540];
const FIRST_TRUNK_DEPARTURE: u32 = 6 * HOUR;
const TRUNK_HEADWAY: u32 = 300;
const LAST_TRUNK_DEPARTURE: u32 = FIRST_TRUNK_DEPARTURE + 48 * TRUNK_HEADWAY;
const SHUTTLE_HEADWAY: u32 = 600;
const HOLIDAY: u32 = 20_260_904;

// The web fixture's feed as bands: a weekday trunk, its Saturday service, a branch and a shuttle;
// on the holiday the Saturday service replaces the weekday one. The unrun lane has no service.
fn fixture_timetable(clock: &LocalClock) -> TransitTimetable {
    let record = transit_record(
        &[
            (WEEKDAYS, 20_260_101, 20_271_231),
            (0b010_0000, 20_260_101, 20_271_231),
        ],
        &[
            (HOLIDAY, 0, EXCEPTION_REMOVED),
            (HOLIDAY, 1, EXCEPTION_ADDED),
        ],
        &[
            (TRUNK_LANE, &TRUNK_OFFSETS),
            (BRANCH_LANE, &[0, 120, 420]),
            (SHUTTLE_LANE, &[0, 240]),
            (UNRUN_LANE, &[0, 120]),
        ],
        &[
            (
                0,
                0,
                &[(FIRST_TRUNK_DEPARTURE, LAST_TRUNK_DEPARTURE, TRUNK_HEADWAY)],
            ),
            (0, 1, &[(8 * HOUR, 10 * HOUR, 1800)]),
            (1, 0, &[(clock_seconds(6, 5), clock_seconds(10, 5), 1200)]),
            (2, 0, &[(6 * HOUR, 9 * HOUR, SHUTTLE_HEADWAY)]),
        ],
    );
    transit_timetable(&record, clock)
}

fn departure(departure: u32, wait: f64) -> Option<Departure> {
    Some(Departure {
        departure: f64::from(departure),
        wait,
    })
}

#[test]
fn the_next_train_is_the_next_train_at_every_stop() {
    // 2026-09-01 is a Tuesday.
    let wall = clock_seconds(5, 50);
    let timing = fixture_timetable(&clock_on(2026, 9, 1, wall));
    assert!(timing.covers(TRUNK_LANE));
    assert!(!timing.covers(ONE_OFF_LANE));
    let first = FIRST_TRUNK_DEPARTURE;
    assert_eq!(
        timing.board(TRUNK_LANE, 0, 0.0),
        departure(first, f64::from(first - wall))
    );
    let at_third = first + TRUNK_OFFSETS[2];
    assert_eq!(
        timing.board(TRUNK_LANE, 2, 0.0),
        departure(at_third, f64::from(at_third - wall))
    );
    let elapsed = 18 * 60;
    let later = first + 2 * TRUNK_HEADWAY;
    assert_eq!(
        timing.board(TRUNK_LANE, 0, f64::from(elapsed)),
        departure(later, f64::from(later - wall - elapsed))
    );
    assert_eq!(timing.board(TRUNK_LANE, 9, 0.0), None);
}

#[test]
fn a_lane_the_record_names_but_never_runs_is_covered_with_no_trains() {
    let timing = fixture_timetable(&clock_on(2026, 9, 1, clock_seconds(5, 50)));
    assert!(timing.covers(UNRUN_LANE));
    assert_eq!(timing.board(UNRUN_LANE, 0, 0.0), None);
}

#[test]
fn standing_on_the_platform_as_a_train_leaves_catches_it() {
    let timing = fixture_timetable(&clock_on(2026, 9, 1, 6 * HOUR));
    assert_eq!(
        timing.board(TRUNK_LANE, 0, 0.0),
        departure(FIRST_TRUNK_DEPARTURE, 0.0)
    );
    assert_eq!(
        timing.board(TRUNK_LANE, 0, 1.0),
        departure(
            FIRST_TRUNK_DEPARTURE + TRUNK_HEADWAY,
            f64::from(TRUNK_HEADWAY - 1)
        )
    );
}

#[test]
fn the_last_train_is_the_last_and_tomorrows_is_tomorrows() {
    let wall = clock_seconds(9, 56);
    let timing = fixture_timetable(&clock_on(2026, 9, 1, wall));
    assert_eq!(
        timing.board(TRUNK_LANE, 0, 0.0),
        departure(LAST_TRUNK_DEPARTURE, f64::from(LAST_TRUNK_DEPARTURE - wall))
    );
    let tomorrow = FIRST_TRUNK_DEPARTURE + 86_400;
    assert_eq!(
        timing.board(TRUNK_LANE, 0, 600.0),
        departure(tomorrow, f64::from(tomorrow - wall - 600))
    );
}

#[test]
fn a_holiday_runs_the_saturday_service_and_nothing_else() {
    let timing = fixture_timetable(&clock_on(2026, 9, 4, 12 * HOUR));
    assert_eq!(timing.board(BRANCH_LANE, 0, 0.0), None);
    let saturday = 8 * HOUR + 86_400;
    assert_eq!(
        timing.board(TRUNK_LANE, 0, 0.0),
        departure(saturday, f64::from(saturday - 12 * HOUR))
    );
}

#[test]
fn a_frequency_service_boards_off_its_headway() {
    let wall = clock_seconds(6, 1);
    let timing = fixture_timetable(&clock_on(2026, 9, 1, wall));
    let next = 6 * HOUR + SHUTTLE_HEADWAY;
    assert_eq!(
        timing.board(SHUTTLE_LANE, 0, 0.0),
        departure(next, f64::from(next - wall))
    );
}

#[test]
fn a_service_past_its_calendars_still_boards_beside_a_current_one() {
    let (muni, bart) = (0x0a0a_0a0a, 0x0b0b_0b0b);
    let all_day: &[(u32, u32, u32)] = &[(6 * HOUR, 22 * HOUR, 600)];
    let record = transit_record(
        &[
            (WEEKDAYS, 20_260_101, 20_260_831),
            (WEEKDAYS, 20_260_101, 20_261_231),
        ],
        &[],
        &[(muni, &[0, 600]), (bart, &[0, 900])],
        &[(0, 0, all_day), (1, 1, all_day)],
    );
    // Friday noon.
    let timing = transit_timetable(&record, &clock_on(2026, 9, 4, 12 * HOUR));
    assert!(timing.board(muni, 0, 0.0).is_some());
    assert!(timing.board(bart, 0, 0.0).is_some());
}

const NORTH: &str = "North Terminal";
const SOUTH: &str = "South Terminal";
const MIDDLE: &str = "Middle Terminal";
const HARBOR_CROSSING: u32 = 25 * 60;

fn harbor_graph(baked_seconds: u16, piers: [&str; 2]) -> Graph {
    test_graph::build(&GraphSpec {
        nodes: vec![NodeSpec::default(); 2],
        edges: vec![EdgeSpec {
            kind: KIND_FERRY,
            duration_seconds: baked_seconds,
            ..EdgeSpec::walk(0, 1, 8000.0)
        }],
        names: piers.map(str::to_owned).to_vec(),
        ferry_endpoints: vec![(0, 0, 1)],
        ..GraphSpec::default()
    })
}

fn sailings(clocks: &[u32], crossing: u32) -> Vec<(u32, u32)> {
    clocks.iter().map(|&at| (at, crossing)).collect()
}

// Deliberately asymmetric, so the reverse leg must read its own list.
fn harbor_record(mask: u8, outbound: &[u32], inbound: &[u32]) -> Vec<u8> {
    ferry_record(
        mask,
        "Harbor Line",
        &[
            (NORTH, SOUTH, &sailings(outbound, HARBOR_CROSSING)),
            (SOUTH, NORTH, &sailings(inbound, HARBOR_CROSSING)),
        ],
    )
}

fn ferry_fields(graph: &Graph, record: &[u8], clock: &LocalClock) -> RouteFields {
    let schedule = FerrySchedule::from_bytes(record, None).expect("the record decodes");
    fields_with(schedule.timetable(graph, clock), None)
}

// 2026-08-12 is a Wednesday.
fn wednesday(hours: u32, minutes: u32) -> LocalClock {
    clock_on(2026, 8, 12, clock_seconds(hours, minutes))
}

fn harbor_seconds(record: &[u8], clock: &LocalClock, from_node: usize, elapsed: f64) -> f64 {
    let graph = harbor_graph(9999, [NORTH, SOUTH]);
    let fields = ferry_fields(&graph, record, clock);
    Network {
        graph: &graph,
        fields: &fields,
    }
    .raw_seconds(0, from_node, elapsed)
}

#[test]
fn the_pier_wait_is_for_the_next_sailing_not_half_a_headway() {
    let record = harbor_record(
        WEEKDAYS,
        &[
            clock_seconds(8, 0),
            clock_seconds(9, 0),
            clock_seconds(10, 0),
        ],
        &[clock_seconds(8, 30)],
    );
    let expected = f64::from(50 * 60 + HARBOR_CROSSING);
    assert_eq!(harbor_seconds(&record, &wednesday(8, 10), 0, 0.0), expected);
    assert_eq!(
        harbor_seconds(&record, &wednesday(7, 10), 0, f64::from(HOUR)),
        expected
    );
}

#[test]
fn each_ferry_direction_reads_its_own_timetable() {
    let record = harbor_record(
        WEEKDAYS,
        &[clock_seconds(8, 0), clock_seconds(9, 0)],
        &[clock_seconds(8, 15), clock_seconds(8, 45)],
    );
    let clock = wednesday(8, 5);
    let crossing = f64::from(HARBOR_CROSSING);
    assert_eq!(
        harbor_seconds(&record, &clock, 0, 0.0),
        55.0 * 60.0 + crossing
    );
    assert_eq!(
        harbor_seconds(&record, &clock, 1, 0.0),
        10.0 * 60.0 + crossing
    );
}

#[test]
fn after_the_last_boat_the_ferry_is_unusable_not_cheap() {
    let record = harbor_record(WEEKDAYS, &[clock_seconds(8, 0)], &[clock_seconds(8, 30)]);
    let graph = harbor_graph(600, [NORTH, SOUTH]);
    let fields = ferry_fields(&graph, &record, &wednesday(23, 30));
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    assert_eq!(network.raw_seconds(0, 0, 0.0), f64::INFINITY);
    assert_eq!(
        network.eff_seconds(0, &ferry_weights(0.0, 0.5, true), 0.0, 0),
        f64::INFINITY
    );
}

#[test]
fn a_sailing_on_the_next_service_day_is_reachable_across_midnight() {
    let record = harbor_record(
        WEEKDAYS,
        &[clock_seconds(0, 30), clock_seconds(8, 0)],
        &[clock_seconds(0, 45)],
    );
    assert_eq!(
        harbor_seconds(&record, &wednesday(23, 50), 0, 0.0),
        f64::from(40 * 60 + HARBOR_CROSSING)
    );
}

#[test]
fn a_pier_wait_past_the_cap_is_unusable() {
    let record = harbor_record(WEEKDAYS, &[clock_seconds(8, 0)], &[clock_seconds(8, 30)]);
    assert_eq!(
        harbor_seconds(&record, &wednesday(5, 0), 0, 0.0),
        f64::INFINITY
    );
}

#[test]
fn the_ferry_weight_discounts_the_crossing_and_never_the_wait() {
    let record = harbor_record(WEEKDAYS, &[clock_seconds(8, 30)], &[clock_seconds(8, 30)]);
    let graph = harbor_graph(600, [NORTH, SOUTH]);
    let fields = ferry_fields(&graph, &record, &wednesday(8, 0));
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    let (wait, crossing) = (30.0 * 60.0, f64::from(HARBOR_CROSSING));
    let priced = |ferry: f64| network.eff_seconds(0, &ferry_weights(0.0, ferry, true), 0.0, 0);
    assert!((priced(0.0) - (wait + crossing)).abs() < 1e-6);
    assert!((priced(0.5) - (wait + crossing / 2.0)).abs() < 1e-6);
}

#[test]
fn a_day_the_ferry_does_not_run_has_no_sailings() {
    let record = harbor_record(
        WEEKDAYS,
        &[clock_seconds(8, 0), clock_seconds(9, 0)],
        &[clock_seconds(8, 30)],
    );
    // 2026-08-15 is a Saturday.
    let saturday = clock_on(2026, 8, 15, 8 * HOUR);
    assert_eq!(harbor_seconds(&record, &saturday, 0, 0.0), f64::INFINITY);
}

#[test]
fn the_pier_wait_tracks_real_seconds_not_the_clock_slider() {
    let record = harbor_record(WEEKDAYS, &[clock_seconds(9, 7)], &[clock_seconds(9, 7)]);
    let waits: Vec<f64> = [9 * HOUR, 9 * HOUR + 200, 9 * HOUR + 240]
        .into_iter()
        .map(|seconds| {
            harbor_seconds(&record, &clock_on(2026, 8, 12, seconds), 0, 0.0)
                - f64::from(HARBOR_CROSSING)
        })
        .collect();
    assert_eq!(waits, [420.0, 220.0, 180.0]);
}

#[test]
fn a_weekend_only_run_is_unavailable_on_a_weekday_not_averaged() {
    let record = harbor_record(
        WEEKEND,
        &[clock_seconds(8, 0), clock_seconds(9, 0)],
        &[clock_seconds(8, 30)],
    );
    let graph = harbor_graph(600, [NORTH, SOUTH]);
    let weekday = ferry_fields(&graph, &record, &wednesday(8, 0));
    assert!(
        weekday
            .ferries
            .as_ref()
            .is_some_and(|ferries| ferries.covers(0))
    );
    assert_eq!(
        harbor_seconds(&record, &wednesday(8, 0), 0, 0.0),
        f64::INFINITY
    );
    let saturday = clock_on(2026, 8, 15, 8 * HOUR);
    assert_eq!(
        harbor_seconds(&record, &saturday, 0, 0.0),
        f64::from(HARBOR_CROSSING)
    );
}

#[test]
fn an_edge_whose_piers_name_no_lane_keeps_its_baked_figure() {
    let record = harbor_record(WEEKDAYS, &[clock_seconds(8, 0)], &[clock_seconds(8, 30)]);
    let graph = harbor_graph(600, ["Old Pier", SOUTH]);
    let fields = ferry_fields(&graph, &record, &wednesday(8, 0));
    assert!(
        !fields
            .ferries
            .as_ref()
            .is_some_and(|ferries| ferries.covers(0))
    );
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    assert_eq!(network.raw_seconds(0, 0, 0.0), 600.0);
}

#[test]
fn staying_on_the_boat_costs_nothing_at_the_piers_it_calls_at() {
    let record = ferry_record(
        WEEKDAYS,
        "Harbor Line",
        &[
            (NORTH, MIDDLE, &[(clock_seconds(9, 0), 20 * 60)]),
            (MIDDLE, SOUTH, &[(clock_seconds(9, 20), 20 * 60)]),
        ],
    );
    let ferry = |a: u32, b: u32| EdgeSpec {
        kind: KIND_FERRY,
        duration_seconds: 600,
        ..EdgeSpec::walk(a, b, 8000.0)
    };
    let graph = test_graph::build(&GraphSpec {
        nodes: vec![NodeSpec::default(); 3],
        edges: vec![ferry(0, 1), ferry(1, 2)],
        names: [NORTH, MIDDLE, SOUTH].map(str::to_owned).to_vec(),
        ferry_endpoints: vec![(0, 0, 1), (1, 1, 2)],
        ..GraphSpec::default()
    });
    let fields = ferry_fields(&graph, &record, &wednesday(8, 50));
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    let first = network.raw_seconds(0, 0, 0.0);
    assert_eq!(first, 30.0 * 60.0);
    assert_eq!(network.raw_seconds(1, 1, first), 20.0 * 60.0);
}

#[test]
fn a_sailing_names_its_lanes_route() {
    let record = harbor_record(
        WEEKDAYS,
        &[
            clock_seconds(8, 0),
            clock_seconds(9, 0),
            clock_seconds(10, 15),
        ],
        &[clock_seconds(8, 30), clock_seconds(11, 45)],
    );
    let graph = harbor_graph(600, [NORTH, SOUTH]);
    let fields = ferry_fields(&graph, &record, &wednesday(9, 30));
    let sailing = fields
        .ferries
        .as_ref()
        .and_then(|ferries| ferries.board(0, 0, 0.0))
        .expect("a boat sails");
    assert_eq!(sailing.route, Some("Harbor Line"));
    assert_eq!(sailing.departure, f64::from(clock_seconds(10, 15)));
    assert_eq!(sailing.crossing, f64::from(HARBOR_CROSSING));
}

/// A walking edge's tree cover, or a ferry's baked seconds.
#[derive(Clone, Copy)]
enum Leg {
    Walk(f64),
    Ferry(u16),
}

// Straight edges at absolute coordinates, so lengths match what the A* heuristic reads.
fn ferry_spec(points: &[(f64, f64)], edges: &[(u32, u32, Leg)]) -> GraphSpec {
    let nodes: Vec<NodeSpec> = points
        .iter()
        .map(|&(lat, lng)| NodeSpec {
            qx: (lng / 1e-6).round() as i32,
            qy: (lat / 1e-6).round() as i32,
            component: 0,
        })
        .collect();
    let at = |node: u32| {
        let spec = nodes[node as usize];
        (f64::from(spec.qy) * 1e-6, f64::from(spec.qx) * 1e-6)
    };
    let edges = edges
        .iter()
        .map(|&(a, b, leg)| {
            let ((a_lat, a_lng), (b_lat, b_lng)) = (at(a), at(b));
            let walk = EdgeSpec::walk(a, b, haversine_meters(a_lat, a_lng, b_lat, b_lng) as f32);
            match leg {
                Leg::Walk(cover) => EdgeSpec {
                    cover: (cover * 255.0).round() as u8,
                    ..walk
                },
                Leg::Ferry(seconds) => EdgeSpec {
                    kind: KIND_FERRY,
                    duration_seconds: seconds,
                    ..walk
                },
            }
        })
        .collect();
    GraphSpec {
        origin_lng: 0.0,
        origin_lat: 0.0,
        nodes,
        edges,
        ..GraphSpec::default()
    }
}

fn ferry_graph(points: &[(f64, f64)], edges: &[(u32, u32, Leg)]) -> Graph {
    test_graph::build(&ferry_spec(points, edges))
}

/// A graph and the walk ends a scenario routes between.
struct Scenario {
    name: &'static str,
    graph: Graph,
    start: (usize, usize),
    dest: (usize, usize),
}

impl Scenario {
    fn ends(&self) -> (Snap, Snap) {
        (
            snap_at_node(&self.graph, self.start.0, self.start.1),
            snap_at_node(&self.graph, self.dest.0, self.dest.1),
        )
    }

    fn route(&self, weights: &Weights) -> Option<RouteResult> {
        let (start, dest) = self.ends();
        search(
            &self.graph,
            &fields_with(None, None),
            &start,
            &dest,
            weights,
        )
    }
}

// One ferry shortcut, so the plain walking bound from 0 would overestimate without the credit.
fn shortcut_graph() -> Graph {
    ferry_graph(
        &[(40.7, -74.02), (40.62, -74.08), (40.58, -74.16)],
        &[
            (0, 1, Leg::Ferry(400)),
            (0, 2, Leg::Walk(0.3)),
            (2, 1, Leg::Walk(0.6)),
        ],
    )
}

// A two-ferry chain, so admissibility needs both shortcuts credited.
fn chain_graph() -> Graph {
    ferry_graph(
        &[
            (40.6, -74.12),
            (40.61, -74.06),
            (40.62, -74.05),
            (40.7, -74.0),
            (40.45, -73.85),
        ],
        &[
            (0, 1, Leg::Ferry(300)),
            (1, 2, Leg::Walk(0.4)),
            (2, 3, Leg::Ferry(300)),
            (0, 4, Leg::Walk(0.2)),
            (4, 3, Leg::Walk(0.5)),
        ],
    )
}

// One boat drawn as three hops, whose total saving beats the best two.
fn three_hop_graph() -> Graph {
    ferry_graph(
        &[
            (40.6, -74.1),
            (40.6, -74.04),
            (40.6, -73.98),
            (40.6, -73.92),
            (40.483, -74.01),
        ],
        &[
            (0, 1, Leg::Ferry(900)),
            (1, 2, Leg::Ferry(900)),
            (2, 3, Leg::Ferry(900)),
            (0, 4, Leg::Walk(0.0)),
            (4, 3, Leg::Walk(0.0)),
        ],
    )
}

// The first hop sails the wrong way, so a two-largest credit would settle for the walk.
fn out_and_back_graph() -> Graph {
    ferry_graph(
        &[
            (40.6, -74.0),
            (40.6, -74.16),
            (40.6, -74.1),
            (40.6, -74.04),
            (40.6, -73.98),
            (40.5156, -73.99),
        ],
        &[
            // As slow as walking its span, so its own shortcut is nothing.
            (0, 1, Leg::Ferry(10_391)),
            (1, 2, Leg::Ferry(900)),
            (2, 3, Leg::Ferry(900)),
            (3, 4, Leg::Ferry(900)),
            (0, 5, Leg::Walk(0.0)),
            (5, 4, Leg::Walk(0.0)),
        ],
    )
}

// The Bay's shape: no walking edge across the water.
fn bay_scenario() -> Scenario {
    Scenario {
        name: "bay",
        graph: ferry_graph(
            &[
                (37.7749, -122.4394),
                (37.7955, -122.3937),
                (37.7955, -122.2777),
                (37.8272, -122.2513),
            ],
            &[
                (0, 1, Leg::Walk(0.3)),
                (1, 2, Leg::Ferry(1500)),
                (2, 3, Leg::Walk(0.3)),
            ],
        ),
        start: (0, 0),
        dest: (3, 2),
    }
}

fn ferry_scenarios() -> Vec<Scenario> {
    vec![
        Scenario {
            name: "shortcut",
            graph: shortcut_graph(),
            start: (0, 1),
            dest: (1, 2),
        },
        Scenario {
            name: "shortcut reversed",
            graph: shortcut_graph(),
            start: (1, 2),
            dest: (0, 1),
        },
        Scenario {
            name: "chain",
            graph: chain_graph(),
            start: (0, 3),
            dest: (3, 4),
        },
        Scenario {
            name: "three hops",
            graph: three_hop_graph(),
            start: (0, 3),
            dest: (3, 4),
        },
        Scenario {
            name: "out and back",
            graph: out_and_back_graph(),
            start: (0, 4),
            dest: (4, 5),
        },
    ]
}

const WEIGHT_STEPS: [f64; 3] = [0.0, 0.4, 1.0];

fn ferry_weight_matrix() -> impl Iterator<Item = Weights> {
    WEIGHT_STEPS.into_iter().flat_map(|tree| {
        WEIGHT_STEPS.into_iter().flat_map(move |ferry| {
            [true, false]
                .into_iter()
                .map(move |allow| ferry_weights(tree, ferry, allow))
        })
    })
}

fn assert_ferry_optimum(use_network_meters: bool) {
    let fields = fields_with(None, None);
    for scenario in ferry_scenarios() {
        let (start, dest) = scenario.ends();
        let network = Network {
            graph: &scenario.graph,
            fields: &fields,
        };
        for weights in ferry_weight_matrix() {
            let route = if use_network_meters {
                search_with_network_meters(&scenario.graph, &fields, &start, &dest, &weights)
            } else {
                search(&scenario.graph, &fields, &start, &dest, &weights)
            };
            let label = format!("{} {weights:?}", scenario.name);
            let route = route.expect(&label);
            let optimum = dijkstra_cost(&network, &start, &dest, &weights);
            assert!((route.cost - optimum).abs() < 1e-3, "{label}");
        }
    }
}

#[test]
fn ferry_a_star_matches_the_dijkstra_oracle() {
    assert_ferry_optimum(false);
}

#[test]
fn the_network_estimate_leaves_the_ferry_optimum_alone() {
    assert_ferry_optimum(true);
}

#[test]
fn the_sole_crossing_is_optimal_and_barring_it_leaves_no_route() {
    let scenario = bay_scenario();
    let (start, dest) = scenario.ends();
    let fields = fields_with(None, None);
    let network = Network {
        graph: &scenario.graph,
        fields: &fields,
    };
    for tree in WEIGHT_STEPS {
        for ferry in WEIGHT_STEPS {
            let weights = ferry_weights(tree, ferry, true);
            let route = scenario.route(&weights).expect("the boat crosses");
            let optimum = dijkstra_cost(&network, &start, &dest, &weights);
            assert!((route.cost - optimum).abs() < 1e-3, "{weights:?}");
            assert!(scenario.route(&ferry_weights(tree, ferry, false)).is_none());
        }
    }
}

#[test]
fn the_big_shortcut_boards_the_ferry_when_allowed() {
    let scenario = &ferry_scenarios()[0];
    for ferry in WEIGHT_STEPS {
        let route = scenario
            .route(&ferry_weights(1.0, ferry, true))
            .expect("a route");
        assert!(has_kind(&route, EdgeKind::Ferry), "{ferry}");
    }
}

fn chain_route() -> (Graph, RouteResult) {
    let scenario = ferry_scenarios().swap_remove(2);
    let route = scenario
        .route(&ferry_weights(1.0, 0.4, true))
        .expect("a route");
    (scenario.graph, route)
}

#[test]
fn the_chain_boards_both_ferries_each_a_leg_of_its_own() {
    let (graph, route) = chain_route();
    let boats: Vec<usize> = route
        .steps
        .iter()
        .filter(|step| step.kind == EdgeKind::Ferry)
        .map(|step| step.edge)
        .collect();
    assert_eq!(boats.len(), 2);
    // No timetable, so each crossing is the baked figure with no wait.
    let legs: Vec<(f64, f64, usize, usize, Option<f64>)> = route
        .ferries
        .iter()
        .map(|leg| {
            assert_eq!(leg.route, None);
            (
                leg.wait_seconds,
                leg.crossing_seconds,
                leg.rides_before,
                leg.hops,
                leg.departure_seconds,
            )
        })
        .collect();
    let expected: Vec<_> = boats
        .iter()
        .map(|&edge| (0.0, graph.duration_seconds(edge), 0, 1, None))
        .collect();
    assert_eq!(legs, expected);
}

#[test]
fn the_ferry_chip_is_the_crossings_share_of_the_trip() {
    let (_, route) = chain_route();
    let crossing: f64 = route.ferries.iter().map(|leg| leg.crossing_seconds).sum();
    assert!(crossing > 0.0);
    assert!((route.factor_seconds.ferry - crossing).abs() < 1e-6);
    assert!((route.factors.ferry - crossing / route.travel_seconds).abs() < 1e-6);
    assert!(route.factors.ferry < 1.0);
}

#[test]
fn barred_ferries_are_never_boarded_whatever_the_ferry_weight() {
    for scenario in ferry_scenarios() {
        let mut baseline = None;
        for ferry in WEIGHT_STEPS {
            let route = scenario
                .route(&ferry_weights(1.0, ferry, false))
                .expect(scenario.name);
            assert!(!has_kind(&route, EdgeKind::Ferry), "{}", scenario.name);
            let signature: Vec<(usize, bool)> = route
                .steps
                .iter()
                .map(|step| (step.edge, step.forward))
                .collect();
            assert_eq!(
                baseline.get_or_insert_with(|| signature.clone()),
                &signature
            );
        }
    }
}

// The graph is undirected and these costs time-independent, so distances out of the goal are costs into it.
fn costs_to(network: &Network, goal: usize, weights: &Weights) -> Vec<f64> {
    let graph = network.graph;
    let mut distance = vec![f64::INFINITY; graph.node_count()];
    let mut settled = vec![false; graph.node_count()];
    distance[goal] = 0.0;
    while let Some(node) = (0..graph.node_count())
        .filter(|&node| !settled[node] && distance[node].is_finite())
        .min_by(|&left, &right| distance[left].total_cmp(&distance[right]))
    {
        settled[node] = true;
        for edge in graph.neighbors(node) {
            let neighbor = graph.other_end(edge, node);
            let relaxed = distance[node] + network.eff_seconds(edge, weights, 0.0, node);
            distance[neighbor] = distance[neighbor].min(relaxed);
        }
    }
    distance
}

#[test]
fn the_estimate_to_a_pier_never_beats_the_cost_of_getting_there() {
    let fields = fields_with(None, None);
    for (graph, goal) in [(three_hop_graph(), 3), (out_and_back_graph(), 4)] {
        let network = Network {
            graph: &graph,
            fields: &fields,
        };
        for tree in WEIGHT_STEPS {
            for ferry in WEIGHT_STEPS {
                let weights = ferry_weights(tree, ferry, true);
                let truth = costs_to(&network, goal, &weights);
                let credit = network.ferry_credit(&weights) + network.transit_credit(&weights);
                for (node, truth) in truth.iter().enumerate() {
                    let meters = haversine_meters(
                        graph.node_lat(node),
                        graph.node_lng(node),
                        graph.node_lat(goal),
                        graph.node_lng(goal),
                    );
                    let estimate = 0_f64
                        .max(network.walk_seconds_coeff(&weights) * meters - credit)
                        .max(network.heuristic_floor(&weights) * meters);
                    assert!(estimate <= truth + 1e-6, "node {node} {weights:?}");
                }
            }
        }
    }
}

#[test]
fn the_four_hop_line_is_ridden_rather_than_walked_round() {
    let scenario = ferry_scenarios().swap_remove(4);
    let route = scenario
        .route(&ferry_weights(0.0, 0.0, true))
        .expect("a route");
    assert_eq!(count_kind(&route, EdgeKind::Ferry), 4);
}

const WEST_TERMINAL: &str = "West Ferry Building";
const EAST_TERMINAL: &str = "East Ferry Terminal";
const BAY_CROSSING: u32 = 25 * 60;

// The ferry 2 -> 3 is the only edge between the two chains, roughly Ferry Building to Jack London.
fn bay_graph() -> Graph {
    let walk = Leg::Walk(0.3);
    let mut spec = ferry_spec(
        &[
            (37.7749, -122.4394),
            (37.7855, -122.4058),
            (37.7955, -122.3937),
            (37.7955, -122.2777),
            (37.8044, -122.2712),
            (37.8272, -122.2513),
        ],
        &[
            (0, 1, walk),
            (1, 2, walk),
            (2, 3, Leg::Ferry(BAY_CROSSING as u16)),
            (3, 4, walk),
            (4, 5, walk),
        ],
    );
    spec.names = vec![WEST_TERMINAL.to_owned(), EAST_TERMINAL.to_owned()];
    spec.ferry_endpoints = vec![(2, 0, 1)];
    test_graph::build(&spec)
}

// SF Bay Ferry's weekday Oakland sailings: 07:05 to 21:20, nothing overnight.
fn bay_fields(graph: &Graph, hours: u32, minutes: u32) -> RouteFields {
    let clocks: Vec<u32> = [
        (7, 5),
        (8, 20),
        (9, 35),
        (11, 20),
        (14, 10),
        (16, 0),
        (17, 20),
        (18, 30),
        (20, 0),
        (21, 20),
    ]
    .into_iter()
    .map(|(hours, minutes)| clock_seconds(hours, minutes))
    .collect();
    let lane = sailings(&clocks, BAY_CROSSING);
    let record = ferry_record(
        EVERY_DAY,
        "Bay Line",
        &[
            (WEST_TERMINAL, EAST_TERMINAL, &lane),
            (EAST_TERMINAL, WEST_TERMINAL, &lane),
        ],
    );
    ferry_fields(graph, &record, &wednesday(hours, minutes))
}

fn bay_route(graph: &Graph, fields: &RouteFields, allow_ferries: bool) -> Option<RouteResult> {
    let start = snap_at_node(graph, 0, 0);
    let dest = snap_at_node(graph, 5, 4);
    search(
        graph,
        fields,
        &start,
        &dest,
        &ferry_weights(0.8, 0.1, allow_ferries),
    )
}

#[test]
fn a_bay_crossing_in_service_hours_walks_then_boats_then_walks() {
    let graph = bay_graph();
    let route = bay_route(&graph, &bay_fields(&graph, 9, 0), true).expect("a route");
    let kinds: Vec<EdgeKind> = route.steps.iter().map(|step| step.kind).collect();
    assert_eq!(count_kind(&route, EdgeKind::Ferry), 1);
    let boat = kinds.iter().position(|&kind| kind == EdgeKind::Ferry);
    assert!(boat.is_some_and(|boat| boat > 0 && boat < kinds.len() - 1));
}

#[test]
fn the_wait_for_the_boat_is_in_the_reported_time() {
    let graph = bay_graph();
    // The walk to the pier is about an hour: 06:00 catches the 07:05, 09:00 just misses the 09:35.
    let early = bay_route(&graph, &bay_fields(&graph, 6, 0), true).expect("early");
    let late = bay_route(&graph, &bay_fields(&graph, 9, 0), true).expect("late");
    let walked = |route: &RouteResult| -> f64 {
        route
            .steps
            .iter()
            .filter(|step| step.kind != EdgeKind::Ferry)
            .map(|step| step.length_meters)
            .sum()
    };
    assert!((walked(&late) - walked(&early)).abs() < 0.5);
    assert!(late.travel_seconds - early.travel_seconds > f64::from(HOUR));
}

#[test]
fn after_the_last_boat_the_bay_has_no_route_at_all() {
    let graph = bay_graph();
    assert!(bay_route(&graph, &bay_fields(&graph, 22, 30), true).is_none());
    // The zero-wait ferry credit still promises a shortcut, so this pins that the search ends.
    assert!(bay_route(&graph, &bay_fields(&graph, 2, 0), true).is_none());
}

#[test]
fn the_wait_cap_is_measured_at_the_pier_not_the_front_door() {
    let graph = bay_graph();
    assert!(bay_route(&graph, &bay_fields(&graph, 4, 30), true).is_none());
    assert!(bay_route(&graph, &bay_fields(&graph, 4, 45), true).is_some());
}

#[test]
fn barring_ferries_leaves_the_bay_unreachable_rather_than_walkable() {
    let graph = bay_graph();
    assert!(bay_route(&graph, &bay_fields(&graph, 9, 0), false).is_none());
}

#[test]
fn the_pier_wait_a_region_will_bear_is_its_own() {
    let graph = bay_graph();
    let mut fields = bay_fields(&graph, 4, 30);
    assert!(bay_route(&graph, &fields, true).is_none());
    fields.max_ferry_wait_seconds = 150.0 * 60.0;
    assert!(bay_route(&graph, &fields, true).is_some());
    fields.max_ferry_wait_seconds = 60.0 * 60.0;
    assert!(bay_route(&graph, &fields, true).is_none());
}

const ALIGHT_SECONDS: u16 = 30;
const RIDE_SECONDS: u16 = 180;
const FIRST_DEPARTURE: u32 = 8 * HOUR;
const HEADWAY: u32 = 600;
const LAST_DEPARTURE: u32 = 10 * HOUR;
const SPLIT_HEADWAY: u32 = 120;
const STATION_Y: i32 = 900;
const EAST_X: i32 = 14_000;
const SIDEWALK_COVER: f64 = 0.5;
const LANE_ID: u32 = 0x1234_5678;
const UNSCHEDULED_LANE: u32 = 0x0bad_0bad;
const PLATFORM_SETBACK_METERS: f64 = 251.0;

const WEST_SIDEWALK: usize = 0;
const EAST_SIDEWALK: usize = 1;
const WEST_BOARD: usize = 4;
const WEST_ALIGHT: usize = 5;
const RIDE_EDGE: usize = 6;

fn units_to_meters(qx: i32, qy: i32) -> f64 {
    let (lat, lng) = (40.7, -74.0);
    haversine_meters(
        lat,
        lng,
        lat + f64::from(qy) * 1e-6,
        lng + f64::from(qx) * 1e-6,
    )
}

fn access_walk_seconds() -> u16 {
    (units_to_meters(0, STATION_Y) / WALK_METERS_PER_SECOND).round() as u16
}

// Down into the west station and back up.
fn access_seconds() -> u16 {
    90 + access_walk_seconds()
}

// Across the pavement to the east stop, which is curbside.
fn east_access_seconds() -> u16 {
    30 + access_walk_seconds()
}

fn ride_trip_seconds() -> f64 {
    f64::from(access_seconds())
        + BOARDING_SECONDS
        + f64::from(RIDE_SECONDS + ALIGHT_SECONDS + east_access_seconds())
}

fn link(a: u32, b: u32, kind: u8, seconds: u16, name: u16) -> EdgeSpec {
    EdgeSpec {
        kind,
        duration_seconds: seconds,
        name_id: name,
        ..EdgeSpec::walk(a, b, 0.0)
    }
}

fn flagged(edge: EdgeSpec, flags: u8) -> EdgeSpec {
    EdgeSpec { flags, ..edge }
}

fn sided(edge: EdgeSpec, side: u8) -> EdgeSpec {
    EdgeSpec { side, ..edge }
}

// Every platform has one, which makes a board and an alight at the same stop impossible.
fn stay_aboard(arrival: u32, boarding: u32) -> EdgeSpec {
    flagged(
        link(arrival, boarding, KIND_RIDE, 0, NAME_NONE),
        STAY_ABOARD_FLAG,
    )
}

// Free and one-way, which blocks a walk-through while a change stays possible.
fn station_turnback(entry: u32, exit: u32, name: u16) -> EdgeSpec {
    flagged(link(exit, entry, KIND_ACCESS, 0, name), EXIT_ONLY_FLAG)
}

// The true geodesic span, which keeps the A* walking floor a lower bound.
fn placed(nodes: &[(i32, i32)], mut edges: Vec<EdgeSpec>, names: &[&str]) -> GraphSpec {
    for edge in &mut edges {
        let (a_x, a_y) = nodes[edge.a as usize];
        let (b_x, b_y) = nodes[edge.b as usize];
        edge.length = haversine_meters(
            40.7 + f64::from(a_y) * 1e-6,
            -74.0 + f64::from(a_x) * 1e-6,
            40.7 + f64::from(b_y) * 1e-6,
            -74.0 + f64::from(b_x) * 1e-6,
        ) as f32;
    }
    GraphSpec {
        nodes: nodes
            .iter()
            .map(|&(qx, qy)| NodeSpec {
                qx,
                qy,
                component: 0,
            })
            .collect(),
        edges,
        names: names.iter().map(|&name| name.to_owned()).collect(),
        ..GraphSpec::default()
    }
}

// Names its short name, then the long name and the feed id right after it in the table.
fn line(color: [u8; 3], short_name: u16) -> RouteSpec {
    RouteSpec {
        color,
        text_color: [0xff, 0xff, 0xff],
        short_name,
        long_name: short_name + 1,
        id: short_name + 2,
    }
}

fn boards(table: &[(u32, u32, u16, u16)]) -> Vec<BoardSpec> {
    table
        .iter()
        .map(|&(edge, lane, route, stop)| BoardSpec {
            edge,
            lane,
            route,
            stop,
        })
        .collect()
}

// A door takes the street and side of the first pavement at its foot, as the tiler names it.
fn doors_onto_pavements(edges: &[EdgeSpec]) -> Vec<DoorSpec> {
    edges
        .iter()
        .enumerate()
        .filter(|(_, door)| door.kind == KIND_ACCESS)
        .filter_map(|(index, door)| {
            edges
                .iter()
                .find(|walk| walk.kind == KIND_SIDEWALK && (walk.a == door.b || walk.b == door.b))
                .map(|pavement| DoorSpec {
                    edge: index as u32,
                    street: pavement.name_id,
                    side: pavement.side,
                })
        })
        .collect()
}

// Trains every `headway` seconds from 08:00 to 10:00 on every lane, every day.
fn line_timetable(lanes: &[(u32, &[u32])], headway: u32, clock: &LocalClock) -> TransitTimetable {
    let band: &[(u32, u32, u32)] = &[(FIRST_DEPARTURE, LAST_DEPARTURE, headway)];
    let lane_specs: Vec<LaneSpec> = (0..lanes.len() as u16)
        .map(|pattern| (pattern, 0, band))
        .collect();
    let record = transit_record(
        &[(EVERY_DAY, 20_200_101, 20_301_231)],
        &[],
        lanes,
        &lane_specs,
    );
    transit_timetable(&record, clock)
}

// A Wednesday, so the everyday service runs.
fn departure_at(seconds_of_day: f64) -> LocalClock {
    clock_on(2026, 9, 2, seconds_of_day as u32)
}

// Leaving a second later than this is a second late for the first train.
fn departure_reaching(approach_seconds: f64) -> LocalClock {
    departure_at(f64::from(FIRST_DEPARTURE) - approach_seconds)
}

fn transit_weights() -> Weights {
    all_allowed()
}

#[test]
fn a_plan_says_the_subway_is_missing_only_when_it_would_ride_without_a_timetable() {
    let mut router = crate::router::Router::new(
        line_graph([LANE_ID; 2], false),
        crate::router::CityConfig::default(),
        crate::router::CityFeeds::default(),
    );
    let clock = departure_at(f64::from(FIRST_DEPARTURE));
    assert!(router.prepare(&clock, &transit_weights()).transit_missing);
    let walking = Weights {
        allow_transit: false,
        ..transit_weights()
    };
    assert!(!router.prepare(&clock, &walking).transit_missing);
    let band: &[(u32, u32, u32)] = &[(FIRST_DEPARTURE, LAST_DEPARTURE, HEADWAY)];
    let record = transit_record(
        &[(EVERY_DAY, 20_200_101, 20_301_231)],
        &[],
        &[(LANE_ID, &[0, u32::from(RIDE_SECONDS)])],
        &[(0, 0, band)],
    );
    router.set_transit(Some(
        TransitSchedule::from_bytes(&record, None).expect("a timetable"),
    ));
    assert!(!router.prepare(&clock, &transit_weights()).transit_missing);
    // A city with no trains has nothing to miss.
    let mut walkable = crate::router::Router::new(
        chain_graph(),
        crate::router::CityConfig::default(),
        crate::router::CityFeeds::default(),
    );
    assert!(!walkable.prepare(&clock, &transit_weights()).transit_missing);
}

// West is a station, east a curbside stop, both on one westbound line; `setback` pulls the platforms
// 251 m off their stations, as a complex's board edges once ran.
fn line_graph(lanes: [u32; 2], setback: bool) -> Graph {
    let setback_units = if setback {
        (PLATFORM_SETBACK_METERS / units_to_meters(1, 0)).round() as i32
    } else {
        0
    };
    let west_platform = (setback_units, STATION_Y);
    let east_platform = (EAST_X - setback_units, STATION_Y);
    let nodes = [
        (0, 0),
        (EAST_X / 2, 0),
        (EAST_X, 0),
        (0, STATION_Y),
        (EAST_X, STATION_Y),
        west_platform,
        east_platform,
        west_platform,
        east_platform,
    ];
    let cover = (SIDEWALK_COVER * 255.0).round() as u8;
    let edges = vec![
        EdgeSpec {
            cover,
            ..link(0, 1, KIND_SIDEWALK, 0, 0)
        },
        EdgeSpec {
            cover,
            ..link(1, 2, KIND_SIDEWALK, 0, 0)
        },
        link(3, 0, KIND_ACCESS, access_seconds(), 1),
        link(4, 2, KIND_ACCESS, east_access_seconds(), 2),
        link(3, 5, KIND_BOARD, 0, 3),
        link(7, 3, KIND_ACCESS, ALIGHT_SECONDS, NAME_NONE),
        link(5, 8, KIND_RIDE, RIDE_SECONDS, 3),
        link(4, 6, KIND_BOARD, 0, 3),
        link(8, 4, KIND_ACCESS, ALIGHT_SECONDS, NAME_NONE),
        stay_aboard(7, 5),
        stay_aboard(8, 6),
    ];
    let names = [
        "Main Street",
        "West Street",
        "East Street",
        "Q",
        "Cross-town Local",
        "q",
    ];
    test_graph::build(&GraphSpec {
        transit_routes: vec![line([0x00, 0x39, 0xa6], 3)],
        board: boards(&[(4, lanes[0], 0, 0), (7, lanes[1], 0, 1)]),
        ride: vec![(6, 0)],
        doors: vec![
            DoorSpec {
                edge: 2,
                street: 0,
                side: 0,
            },
            DoorSpec {
                edge: 3,
                street: 0,
                side: 0,
            },
        ],
        ..placed(&nodes, edges, &names)
    })
}

fn line_fields(clock: &LocalClock) -> RouteFields {
    fields_with(
        None,
        Some(line_timetable(
            &[(LANE_ID, &[0, u32::from(RIDE_SECONDS)])],
            HEADWAY,
            clock,
        )),
    )
}

// Resolved so a walker leaving now catches a train with no wait, making the ride's cost nameable.
fn scheduled_line() -> (Graph, RouteFields) {
    (
        line_graph([LANE_ID; 2], false),
        line_fields(&departure_reaching(f64::from(access_seconds()))),
    )
}

fn line_ends(graph: &Graph) -> (Snap, Snap) {
    (
        snap_at_node(graph, 0, WEST_SIDEWALK),
        snap_at_node(graph, 2, EAST_SIDEWALK),
    )
}

fn line_route(graph: &Graph, fields: &RouteFields, weights: &Weights) -> RouteResult {
    let (start, dest) = line_ends(graph);
    search(graph, fields, &start, &dest, weights).expect("a route")
}

#[test]
fn the_line_is_a_way_through_at_no_penalty_and_a_detour_at_the_top() {
    let (graph, fields) = scheduled_line();
    let ridden = line_route(&graph, &fields, &transit_weights());
    assert!(has_kind(&ridden, EdgeKind::Ride));
    assert!((ridden.travel_seconds - ride_trip_seconds()).abs() < 1e-6);
    let walked = line_route(
        &graph,
        &fields,
        &Weights {
            transit: MAX_TRANSIT_WEIGHT,
            ..transit_weights()
        },
    );
    assert!(
        walked
            .steps
            .iter()
            .all(|step| step.kind == EdgeKind::Sidewalk)
    );
}

#[test]
fn the_platform_wait_is_the_bands_and_is_in_the_reported_time() {
    let (graph, fields) = scheduled_line();
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    let late = 400.0;
    let expected = f64::from(HEADWAY) - late + BOARDING_SECONDS;
    let priced = network.board_seconds(WEST_BOARD, f64::from(access_seconds()) + late);
    assert!((priced - expected).abs() < 1e-6);
    assert_eq!(graph.stop_index_of(WEST_BOARD), Some(0));

    let waiting = line_fields(&departure_reaching(f64::from(access_seconds()) - late));
    let route = line_route(&graph, &waiting, &transit_weights());
    assert!(has_kind(&route, EdgeKind::Ride));
    let wait = f64::from(HEADWAY) - late;
    assert!((route.travel_seconds - (ride_trip_seconds() + wait)).abs() < 1e-6);
    // The wait counts as rail time, since the line costs you it.
    let rail = wait + BOARDING_SECONDS + f64::from(RIDE_SECONDS);
    assert!((route.transit_seconds - rail).abs() < 1e-6);
}

#[test]
fn past_the_last_train_the_line_is_no_way_anywhere() {
    let graph = line_graph([LANE_ID; 2], false);
    let fields = line_fields(&departure_at(f64::from(LAST_DEPARTURE + HOUR)));
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    assert_eq!(network.board_seconds(WEST_BOARD, 0.0), f64::INFINITY);
    let route = line_route(&graph, &fields, &transit_weights());
    assert!(!has_kind(&route, EdgeKind::Ride));
}

#[test]
fn a_lane_the_timetable_does_not_name_is_no_train() {
    let graph = line_graph([UNSCHEDULED_LANE; 2], false);
    let fields = line_fields(&departure_reaching(f64::from(access_seconds())));
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    assert_eq!(network.board_seconds(WEST_BOARD, 0.0), f64::INFINITY);
    let route = line_route(&graph, &fields, &transit_weights());
    assert!(!has_kind(&route, EdgeKind::Ride));

    let unloaded = fields_with(None, None);
    let network = Network {
        graph: &graph,
        fields: &unloaded,
    };
    assert_eq!(network.board_seconds(WEST_BOARD, 0.0), f64::INFINITY);
}

#[test]
fn the_transit_gate_bars_the_board_edge_not_the_pavement() {
    let (graph, fields) = scheduled_line();
    let barred = Weights {
        allow_transit: false,
        ..transit_weights()
    };
    let route = line_route(&graph, &fields, &barred);
    assert!(!has_kind(&route, EdgeKind::Ride));
    assert!((route.walk_meters - 2.0 * graph.length(WEST_SIDEWALK)).abs() < 1e-3);
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    let from = graph.node_a(WEST_BOARD);
    assert_eq!(
        network.eff_seconds(WEST_BOARD, &barred, 0.0, from),
        f64::INFINITY
    );
}

#[test]
fn a_train_is_never_ridden_backwards_nor_a_platform_entered_by_alighting() {
    let (graph, fields) = scheduled_line();
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    let weights = transit_weights();
    let forwards = network.eff_seconds(RIDE_EDGE, &weights, 0.0, graph.node_a(RIDE_EDGE));
    assert!((forwards - f64::from(RIDE_SECONDS)).abs() < 1e-6);
    let backwards = graph.node_b(RIDE_EDGE);
    assert_eq!(
        network.eff_seconds(RIDE_EDGE, &weights, 0.0, backwards),
        f64::INFINITY
    );
    // Walked backwards, the alight would board a train with no wait at all.
    let from_station = graph.node_b(WEST_ALIGHT);
    assert_eq!(
        network.eff_seconds(WEST_ALIGHT, &weights, 0.0, from_station),
        f64::INFINITY
    );
}

#[test]
fn shelter_discounts_the_wait_and_the_ride_to_a_floor() {
    let (graph, fields) = scheduled_line();
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    let dry = Weights {
        shelter: 1.0,
        ..transit_weights()
    };
    let plain = transit_weights();
    let rider = graph.node_a(RIDE_EDGE);
    let sheltered = network.eff_seconds(RIDE_EDGE, &dry, 0.0, rider);
    assert!(sheltered < network.eff_seconds(RIDE_EDGE, &plain, 0.0, rider) / 100.0);
    assert!(sheltered > 0.0);
    let station = graph.node_a(WEST_BOARD);
    let platform = f64::from(access_seconds());
    assert!(
        network.eff_seconds(WEST_BOARD, &dry, platform, station)
            < network.eff_seconds(WEST_BOARD, &plain, platform, station)
    );
}

#[test]
fn shade_prices_the_pavement_and_never_the_ride() {
    let (graph, mut fields) = scheduled_line();
    let plain = transit_weights();
    let rider = graph.node_a(RIDE_EDGE);
    let walker = graph.node_a(WEST_SIDEWALK);
    let priced = |fields: &RouteFields, edge: usize, from: usize, weights: &Weights| {
        Network {
            graph: &graph,
            fields,
        }
        .eff_seconds(edge, weights, 0.0, from)
    };
    let ride_before = priced(&fields, RIDE_EDGE, rider, &plain);
    let walk_before = priced(&fields, WEST_SIDEWALK, walker, &plain);
    // Every edge shaded at about -0.9 all along the walk.
    fields.shade = Some(ShadeField {
        rows: vec![vec![-115; graph.edge_count()]],
        bin_a: vec![Some(0); SCHEDULE_BUCKETS],
        bin_b: vec![0; SCHEDULE_BUCKETS],
        weight_a: vec![1.0 / 128.0; SCHEDULE_BUCKETS],
        weight_b: vec![0.0; SCHEDULE_BUCKETS],
        blended: vec![0.9; SCHEDULE_BUCKETS],
        max_abs: 0.9,
    });
    let shady = Weights {
        shade: -1.0,
        ..plain
    };
    assert!((priced(&fields, RIDE_EDGE, rider, &shady) - ride_before).abs() < 1e-6);
    assert!(priced(&fields, WEST_SIDEWALK, walker, &shady) < walk_before / 5.0);
}

#[test]
fn the_ride_is_in_the_trips_length_and_out_of_its_miles_and_shares() {
    let walk_back = 200.0;
    let graph = line_graph([LANE_ID; 2], false);
    let fields = line_fields(&departure_reaching(
        walk_back / WALK_METERS_PER_SECOND + f64::from(access_seconds()),
    ));
    let (start, dest) = line_ends(&graph);
    let start = Snap {
        meters_from_a: walk_back,
        ..start
    };
    let route = search(&graph, &fields, &start, &dest, &transit_weights()).expect("a ride");
    assert!(has_kind(&route, EdgeKind::Ride));
    assert!((route.walk_meters - walk_back).abs() < 1e-3);
    assert!(route.length_meters > graph.length(RIDE_EDGE));
    // A chip is a share of the whole trip's time, and the ride is time under no canopy.
    let walk_seconds = walk_back / WALK_METERS_PER_SECOND;
    let share = SIDEWALK_COVER * walk_seconds / route.travel_seconds;
    assert!((route.factors.tree - share).abs() < 0.005);
    assert!(route.factors.tree < SIDEWALK_COVER / 2.0);
    let barred = Weights {
        allow_transit: false,
        ..transit_weights()
    };
    let walked = search(&graph, &fields, &start, &dest, &barred).expect("a walk");
    assert!(!has_kind(&walked, EdgeKind::Ride));
    assert!((walked.factors.tree - SIDEWALK_COVER).abs() < 0.005);
}

fn assert_transit_optimum(use_network_meters: bool) {
    let (graph, fields) = scheduled_line();
    let (start, dest) = line_ends(&graph);
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    for transit in [0.0, 0.5, 1.0, 2.0, MAX_TRANSIT_WEIGHT] {
        for shelter in [0.0, 1.0] {
            for allow_transit in [true, false] {
                let weights = Weights {
                    transit,
                    shelter,
                    allow_transit,
                    ..transit_weights()
                };
                let route = if use_network_meters {
                    search_with_network_meters(&graph, &fields, &start, &dest, &weights)
                } else {
                    search(&graph, &fields, &start, &dest, &weights)
                };
                let label = format!("{transit}/{shelter}/{allow_transit}");
                let route = route.expect(&label);
                let optimum = dijkstra_cost(&network, &start, &dest, &weights);
                assert!((route.cost - optimum).abs() < 1e-6, "{label}");
            }
        }
    }
}

#[test]
fn transit_a_star_matches_the_dijkstra_oracle() {
    assert_transit_optimum(false);
}

#[test]
fn the_network_estimate_leaves_the_transit_optimum_alone() {
    assert_transit_optimum(true);
}

fn transit_texts(graph: &Graph, route: &RouteResult) -> Vec<Maneuver> {
    build_directions(graph, route, DirectionsOptions::default())
        .into_iter()
        .filter(|maneuver| matches!(maneuver.kind, ManeuverKind::Transit | ManeuverKind::Station))
        .collect()
}

fn texts(maneuvers: &[Maneuver]) -> Vec<&str> {
    maneuvers
        .iter()
        .map(|maneuver| maneuver.text.as_str())
        .collect()
}

#[test]
fn the_maneuvers_name_the_line_where_it_is_bound_and_both_stations() {
    let (graph, fields) = scheduled_line();
    let route = line_route(&graph, &fields, &transit_weights());
    let maneuvers = transit_texts(&graph, &route);
    assert_eq!(
        texts(&maneuvers),
        [
            "Enter West Street by the stair on Main Street",
            "Take the Q at 8:00 AM toward East Street (1 stop)",
            "Get off at East Street",
            // A curbside stop is left rather than exited.
            "Leave the East Street stop",
        ]
    );
    let ride = &maneuvers[1];
    assert_eq!(ride.duration_seconds, Some(f64::from(RIDE_SECONDS)));
    assert_eq!(ride.stops, Some(1));
    // So progress advances along the ride as it does a ferry.
    assert!((ride.length_meters - graph.length(RIDE_EDGE)).abs() < 1e-3);
}

#[test]
fn the_leg_says_which_train_was_caught_and_for_how_long() {
    let (graph, fields) = scheduled_line();
    let route = line_route(&graph, &fields, &transit_weights());
    assert_eq!(route.rides.len(), 1);
    let leg = &route.rides[0];
    assert_eq!(
        leg.route.as_ref().map(|line| line.short_name.as_str()),
        Some("Q")
    );
    assert_eq!(leg.board_station.as_deref(), Some("West Street"));
    assert_eq!(leg.alight_station.as_deref(), Some("East Street"));
    assert_eq!(leg.stops, 1);
    // Caught with nothing to wait through.
    assert_eq!(leg.wait_seconds, BOARDING_SECONDS);
    assert_eq!(leg.ride_seconds, f64::from(RIDE_SECONDS));
    assert_eq!(leg.departure_seconds, Some(f64::from(FIRST_DEPARTURE)));
    assert!((route.transit_seconds - (leg.wait_seconds + leg.ride_seconds)).abs() < 1e-6);
}

#[test]
fn shelter_is_a_mean_over_the_trip_and_a_ride_is_all_covered() {
    let (graph, fields) = scheduled_line();
    let route = line_route(&graph, &fields, &transit_weights());
    // The station walks are out in the weather; the platform and the train are not.
    let covered = BOARDING_SECONDS + f64::from(RIDE_SECONDS);
    assert!((route.factors.shelter - covered / route.travel_seconds).abs() < 1e-6);
    let walked = line_route(
        &graph,
        &fields,
        &Weights {
            transit: MAX_TRANSIT_WEIGHT,
            ..transit_weights()
        },
    );
    assert_eq!(walked.factors.shelter, 0.0);
}

#[test]
fn the_floor_stays_under_a_board_edge_spanning_a_complex() {
    let graph = line_graph([LANE_ID; 2], true);
    let fields = line_fields(&departure_at(f64::from(FIRST_DEPARTURE)));
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    let length = graph.length(WEST_BOARD);
    assert!((length - PLATFORM_SETBACK_METERS).abs() < 0.5);
    for shelter in [0.0, 0.5, 0.6, 0.9] {
        let weights = Weights {
            shelter,
            ..transit_weights()
        };
        // The wait is at least zero, so the boarding constant alone bounds a board edge.
        let cheapest = BOARDING_SECONDS * transit_multiplier(&weights) / length;
        assert!(network.heuristic_floor(&weights) <= cheapest, "{shelter}");
    }
    // Past half a shelter weight the passage is the cheapest meter.
    let strong = Weights {
        shelter: 0.9,
        ..transit_weights()
    };
    let cheapest = BOARDING_SECONDS * transit_multiplier(&strong) / length;
    assert!((network.heuristic_floor(&strong) - cheapest).abs() < 1e-9);
}

const THREE_STOP_LANE: u32 = 0x0505_0505;

// Riding past a middle stop; the walk is half as long again as the ride, so the train wins.
fn three_stop_graph() -> (Graph, RouteFields) {
    let spacing = 10_500;
    let mut nodes: Vec<(i32, i32)> = (0..3).map(|stop| (stop * spacing, 0)).collect();
    for _ in 0..2 {
        for stop in 0..3 {
            nodes.extend([(stop * spacing, STATION_Y); 2]);
        }
    }
    let entry = |stop: u32| 3 + stop * 2;
    let exit = |stop: u32| 4 + stop * 2;
    let boarding = |stop: u32| 9 + stop * 2;
    let arrival = |stop: u32| 10 + stop * 2;
    let mut edges = vec![
        link(0, 1, KIND_SIDEWALK, 0, 0),
        link(1, 2, KIND_SIDEWALK, 0, 0),
    ];
    for stop in 0..3 {
        let name = 1 + stop as u16;
        edges.extend([
            flagged(
                link(entry(stop), stop, KIND_ACCESS, access_seconds(), name),
                ENTRY_ONLY_FLAG,
            ),
            flagged(
                link(exit(stop), stop, KIND_ACCESS, access_seconds(), name),
                EXIT_ONLY_FLAG,
            ),
            station_turnback(entry(stop), exit(stop), name),
        ]);
    }
    for stop in 0..3 {
        edges.extend([
            link(entry(stop), boarding(stop), KIND_BOARD, 0, 4),
            link(
                arrival(stop),
                exit(stop),
                KIND_ACCESS,
                ALIGHT_SECONDS,
                NAME_NONE,
            ),
            stay_aboard(arrival(stop), boarding(stop)),
        ]);
    }
    for stop in 0..2 {
        edges.push(link(
            boarding(stop),
            arrival(stop + 1),
            KIND_RIDE,
            RIDE_SECONDS,
            4,
        ));
    }
    let doors = doors_onto_pavements(&edges);
    let names = [
        "Main Street",
        "West End",
        "Middle",
        "East End",
        "C",
        "Crosstown Local",
        "c",
    ];
    let graph = test_graph::build(&GraphSpec {
        transit_routes: vec![line([0x00, 0x93, 0x3c], 4)],
        board: boards(&[
            (11, THREE_STOP_LANE, 0, 0),
            (14, THREE_STOP_LANE, 0, 1),
            (17, THREE_STOP_LANE, 0, 2),
        ]),
        ride: vec![(20, 0), (21, 0)],
        doors,
        ..placed(&nodes, edges, &names)
    });
    let ride = u32::from(RIDE_SECONDS);
    let timetable = line_timetable(
        &[(THREE_STOP_LANE, &[0, ride, 2 * ride])],
        SPLIT_HEADWAY,
        &departure_at(f64::from(FIRST_DEPARTURE)),
    );
    (graph, fields_with(None, Some(timetable)))
}

#[test]
fn a_ride_through_a_station_is_one_leg_of_two_stops() {
    let (graph, fields) = three_stop_graph();
    let start = snap_at_node(&graph, 0, 0);
    let dest = snap_at_node(&graph, 2, 1);
    let route = search(&graph, &fields, &start, &dest, &transit_weights()).expect("a ride");
    assert_eq!(route.rides.len(), 1);
    let leg = &route.rides[0];
    assert_eq!(leg.board_station.as_deref(), Some("West End"));
    assert_eq!(leg.alight_station.as_deref(), Some("East End"));
    assert_eq!(leg.stops, 2);
    assert_eq!(leg.ride_seconds, 2.0 * f64::from(RIDE_SECONDS));
    let maneuvers = transit_texts(&graph, &route);
    assert_eq!(
        texts(&maneuvers),
        [
            "Enter West End by the stair on Main Street",
            "Take the C at 8:04 AM toward East End (2 stops)",
            "Get off at East End",
            "Exit East End by the stair on Main Street",
        ]
    );
    assert_eq!(
        maneuvers[1].duration_seconds,
        Some(2.0 * f64::from(RIDE_SECONDS))
    );
    assert_eq!(maneuvers[1].stops, Some(2));
}

const COMPLEX_TRANSFER: usize = 15;
const COMPLEX_FROM_EXIT: usize = 8;
const COMPLEX_TO_ENTRY: usize = 9;
const COMPLEX_TRANSFER_SECONDS: u16 = 90;

// A change between two stations of one complex, 145 m apart: the A to 14 St, the L on from 8 Av.
fn complex_graph() -> (Graph, RouteFields) {
    let east = 1_720;
    let line_y = 19_000;
    let nodes = [
        (0, -line_y - 1_000),
        (east, line_y + 1_000),
        (40_000, 0),
        (0, -600),
        (east, -600),
        (0, -line_y),
        (0, -line_y),
        (0, 0),
        (0, 0),
        (east, 0),
        (east, 0),
        (east, line_y),
        (east, line_y),
        (0, -line_y),
        (0, -line_y),
        (0, 0),
        (0, 0),
        (east, 0),
        (east, 0),
        (east, line_y),
        (east, line_y),
    ];
    let door_seconds = |entry: u32, door: u32| {
        let (from, to) = (nodes[entry as usize], nodes[door as usize]);
        let meters = units_to_meters(to.0 - from.0, to.1 - from.1);
        (90.0 + meters / WALK_METERS_PER_SECOND).round() as u16
    };
    let doors = |entry: u32, exit: u32, door: u32, name: u16| {
        let seconds = door_seconds(entry, door);
        [
            flagged(
                link(entry, door, KIND_ACCESS, seconds, name),
                ENTRY_ONLY_FLAG,
            ),
            flagged(link(exit, door, KIND_ACCESS, seconds, name), EXIT_ONLY_FLAG),
        ]
    };
    let transfer = |exit: u32, entry: u32| {
        flagged(
            link(exit, entry, KIND_ACCESS, COMPLEX_TRANSFER_SECONDS, 6),
            EXIT_ONLY_FLAG | TRANSFER_FLAG,
        )
    };
    let mut edges = vec![
        sided(link(0, 2, KIND_SIDEWALK, 0, 0), 2),
        sided(link(2, 1, KIND_SIDEWALK, 0, 0), 2),
        sided(link(3, 4, KIND_SIDEWALK, 0, 1), 4),
    ];
    edges.extend(doors(5, 6, 0, 2));
    edges.extend(doors(7, 8, 3, 3));
    edges.extend(doors(9, 10, 4, 4));
    edges.extend(doors(11, 12, 1, 5));
    edges.extend([
        station_turnback(5, 6, 2),
        station_turnback(7, 8, 3),
        station_turnback(9, 10, 4),
        station_turnback(11, 12, 5),
        transfer(8, 9),
        transfer(10, 7),
        link(5, 13, KIND_BOARD, 0, 7),
        link(14, 6, KIND_ACCESS, ALIGHT_SECONDS, NAME_NONE),
        link(13, 16, KIND_RIDE, RIDE_SECONDS, 7),
        link(7, 15, KIND_BOARD, 0, 7),
        link(16, 8, KIND_ACCESS, ALIGHT_SECONDS, NAME_NONE),
        link(9, 17, KIND_BOARD, 0, 10),
        link(18, 10, KIND_ACCESS, ALIGHT_SECONDS, NAME_NONE),
        link(17, 20, KIND_RIDE, RIDE_SECONDS, 10),
        link(11, 19, KIND_BOARD, 0, 10),
        link(20, 12, KIND_ACCESS, ALIGHT_SECONDS, NAME_NONE),
        stay_aboard(14, 13),
        stay_aboard(16, 15),
        stay_aboard(18, 17),
        stay_aboard(20, 19),
    ]);
    let door_streets = doors_onto_pavements(&edges);
    let names = [
        "8TH AVE",
        "W 14TH ST",
        "Chambers St",
        "14 St",
        "8 Av",
        "Bedford Av",
        "14 St / 8 Av",
        "A",
        "A line",
        "a",
        "L",
        "L line",
        "l",
    ];
    let (a_lane, l_lane) = (0x0505_0505, 0x0606_0606);
    let graph = test_graph::build(&GraphSpec {
        transit_routes: vec![line([0x00, 0x39, 0xa6], 7), line([0xa7, 0xa9, 0xac], 10)],
        board: boards(&[
            (17, a_lane, 0, 0),
            (20, a_lane, 0, 1),
            (22, l_lane, 1, 0),
            (25, l_lane, 1, 1),
        ]),
        ride: vec![(19, 0), (24, 1)],
        doors: door_streets,
        ..placed(&nodes, edges, &names)
    });
    let offsets: &[u32] = &[0, u32::from(RIDE_SECONDS)];
    let timetable = line_timetable(
        &[(a_lane, offsets), (l_lane, offsets)],
        SPLIT_HEADWAY,
        &departure_at(f64::from(FIRST_DEPARTURE)),
    );
    (graph, fields_with(None, Some(timetable)))
}

fn complex_route(graph: &Graph, fields: &RouteFields) -> RouteResult {
    let start = snap_at_node(graph, 0, 0);
    let dest = snap_at_node(graph, 1, 1);
    search(graph, fields, &start, &dest, &transit_weights()).expect("a ride")
}

#[test]
fn a_change_within_a_complex_takes_the_transfer_at_its_baked_seconds() {
    let (graph, fields) = complex_graph();
    assert!(graph.is_station_transfer(COMPLEX_TRANSFER));
    assert!((graph.length(COMPLEX_TRANSFER) - 145.0).abs() < 0.5);
    // The transfer is named for the complex, which is no station's name.
    assert_eq!(graph.station_name(COMPLEX_FROM_EXIT), Some("14 St"));
    assert_eq!(graph.station_name(COMPLEX_TO_ENTRY), Some("8 Av"));

    let route = complex_route(&graph, &fields);
    let stations: Vec<(Option<&str>, Option<&str>)> = route
        .rides
        .iter()
        .map(|ride| {
            (
                ride.board_station.as_deref(),
                ride.alight_station.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        stations,
        [
            (Some("Chambers St"), Some("14 St")),
            (Some("8 Av"), Some("Bedford Av"))
        ]
    );
    let transfer = route
        .steps
        .iter()
        .find(|step| step.edge == COMPLEX_TRANSFER);
    assert!(transfer.is_some_and(|step| step.forward));
    // The walk between the two stations is underground, sheltered like the platforms.
    let sheltered = f64::from(COMPLEX_TRANSFER_SECONDS + 2 * RIDE_SECONDS);
    assert!(route.factors.shelter * route.travel_seconds >= sheltered);
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    assert_eq!(
        network.raw_seconds(COMPLEX_TRANSFER, COMPLEX_FROM_EXIT, 0.0),
        f64::from(COMPLEX_TRANSFER_SECONDS)
    );
    // One way only: no path backs up the transfer onto the platform it left.
    assert_eq!(
        network.eff_seconds(COMPLEX_TRANSFER, &transit_weights(), 0.0, COMPLEX_TO_ENTRY),
        f64::INFINITY
    );
}

#[test]
fn a_change_within_a_complex_names_both_stations_the_line_and_the_walk() {
    let (graph, fields) = complex_graph();
    let route = complex_route(&graph, &fields);
    let maneuvers = transit_texts(&graph, &route);
    assert_eq!(
        texts(&maneuvers),
        [
            "Enter Chambers St by the stair on the east side of 8th Avenue",
            "Take the A at 8:04 AM toward 14 St (1 stop)",
            "Change at 14 St for the L at 8 Av (500 ft, ~1½ min)",
            "Take the L at 8:10 AM toward Bedford Av (1 stop)",
            "Get off at Bedford Av",
            "Exit Bedford Av by the stair on the east side of 8th Avenue",
        ]
    );
    let change = &maneuvers[2];
    assert_eq!(change.station, Some(StationAction::Change));
    assert!((change.length_meters - 145.0).abs() < 0.5);
}

const SPLIT_WEST_CORNER: usize = 0;
const SPLIT_EAST_CORNER: usize = 1;
const SPLIT_WEST_SIDEWALK: usize = 0;
const SPLIT_SOUTH_SIDEWALK: usize = 1;
const SPLIT_EAST_SIDEWALK: usize = 2;
const SPLIT_NORTH_SIDEWALK: usize = 4;
const SPLIT_EAST_DOOR: usize = 6;
const SPLIT_EXIT_DOOR: usize = 8;
const SPLIT_ELEVATOR_DOOR: usize = 10;
const SPLIT_UPTOWN_BOARD: usize = 19;
const SPLIT_DOWNTOWN_BOARD: usize = 24;
const SIDE_EAST: u8 = 2;
const SIDE_WEST: u8 = 4;

// One station whose east pavement's doors reach uptown and whose west lift reaches downtown, with
// a station each way up and down the line. `exit_door_flags` sets the nearer east stair's bits.
fn split_station_spec(exit_door_flags: u8) -> GraphSpec {
    let (half, door_y, exit_y, north_y, south_y) = (400, 600, 200, 18_000, -18_000);
    let nodes = [
        (-half, 0),
        (half, 0),
        (-half, door_y),
        (half, door_y),
        (half, exit_y),
        (half, north_y),
        (-half, south_y),
        (0, door_y),
        (0, door_y),
        (0, door_y),
        (0, door_y),
        (0, north_y),
        (0, north_y),
        (0, south_y),
        (0, south_y),
        (0, door_y),
        (0, door_y),
        (0, north_y),
        (0, south_y),
        (0, door_y),
        (0, door_y),
        (0, north_y),
        (0, south_y),
    ];
    // A lift has the dearer base.
    let door_seconds = |station: u32, door: u32, base: f64| {
        let (from, to) = (nodes[station as usize], nodes[door as usize]);
        let meters = units_to_meters(to.0 - from.0, to.1 - from.1);
        (base + meters / WALK_METERS_PER_SECOND).round() as u16
    };
    let door = |from: u32, door: u32, base: f64, name: u16, flags: u8| {
        let seconds = door_seconds(from, door, base);
        flagged(link(from, door, KIND_ACCESS, seconds, name), flags)
    };
    let edges = vec![
        sided(link(0, 2, KIND_SIDEWALK, 0, 0), SIDE_WEST),
        sided(link(0, 6, KIND_SIDEWALK, 0, 0), SIDE_WEST),
        sided(link(1, 4, KIND_SIDEWALK, 0, 0), SIDE_EAST),
        sided(link(4, 3, KIND_SIDEWALK, 0, 0), SIDE_EAST),
        sided(link(3, 5, KIND_SIDEWALK, 0, 0), SIDE_EAST),
        link(0, 1, KIND_CROSSING, 0, 1),
        door(7, 3, 90.0, 2, ENTRY_ONLY_FLAG),
        door(8, 3, 90.0, 2, EXIT_ONLY_FLAG),
        door(8, 4, 90.0, 2, exit_door_flags),
        station_turnback(7, 8, 2),
        door(9, 2, 150.0, 2, ELEVATOR_FLAG | ENTRY_ONLY_FLAG),
        door(10, 2, 150.0, 2, ELEVATOR_FLAG | EXIT_ONLY_FLAG),
        station_turnback(9, 10, 2),
        door(11, 5, 90.0, 3, ENTRY_ONLY_FLAG),
        door(12, 5, 90.0, 3, EXIT_ONLY_FLAG),
        station_turnback(11, 12, 3),
        door(13, 6, 90.0, 4, ENTRY_ONLY_FLAG),
        door(14, 6, 90.0, 4, EXIT_ONLY_FLAG),
        station_turnback(13, 14, 4),
        link(7, 15, KIND_BOARD, 0, 5),
        link(19, 8, KIND_ACCESS, ALIGHT_SECONDS, NAME_NONE),
        link(15, 21, KIND_RIDE, RIDE_SECONDS, 5),
        link(11, 17, KIND_BOARD, 0, 5),
        link(21, 12, KIND_ACCESS, ALIGHT_SECONDS, NAME_NONE),
        link(9, 16, KIND_BOARD, 0, 5),
        link(20, 10, KIND_ACCESS, ALIGHT_SECONDS, NAME_NONE),
        link(16, 22, KIND_RIDE, RIDE_SECONDS, 5),
        link(13, 18, KIND_BOARD, 0, 5),
        link(22, 14, KIND_ACCESS, ALIGHT_SECONDS, NAME_NONE),
        stay_aboard(19, 15),
        stay_aboard(21, 17),
        stay_aboard(20, 16),
        stay_aboard(22, 18),
    ];
    let door_streets = doors_onto_pavements(&edges);
    let names = [
        "FLATBUSH AVE",
        "FULTON ST",
        "Bridge St",
        "Vine St",
        "Harbor St",
        "B",
        "Crosstown Express",
        "b",
    ];
    GraphSpec {
        transit_routes: vec![line([0xff, 0x63, 0x19], 5)],
        board: boards(&[
            (19, SPLIT_UPTOWN_LANE, 0, 0),
            (22, SPLIT_UPTOWN_LANE, 0, 1),
            (24, SPLIT_DOWNTOWN_LANE, 0, 0),
            (27, SPLIT_DOWNTOWN_LANE, 0, 1),
        ]),
        ride: vec![(21, 0), (26, 0)],
        doors: door_streets,
        ..placed(&nodes, edges, &names)
    }
}

const SPLIT_UPTOWN_LANE: u32 = 0x0101_0101;
const SPLIT_DOWNTOWN_LANE: u32 = 0x0202_0202;

fn split_fields() -> RouteFields {
    let offsets: &[u32] = &[0, u32::from(RIDE_SECONDS)];
    let timetable = line_timetable(
        &[(SPLIT_UPTOWN_LANE, offsets), (SPLIT_DOWNTOWN_LANE, offsets)],
        SPLIT_HEADWAY,
        &departure_at(f64::from(FIRST_DEPARTURE)),
    );
    fields_with(None, Some(timetable))
}

fn doors_used(route: &RouteResult) -> Vec<usize> {
    route
        .steps
        .iter()
        .filter(|step| step.kind == EdgeKind::Access)
        .map(|step| step.edge)
        .collect()
}

fn station_texts(graph: &Graph, route: &RouteResult) -> Vec<String> {
    build_directions(graph, route, DirectionsOptions::default())
        .into_iter()
        .filter(|maneuver| maneuver.kind == ManeuverKind::Station)
        .map(|maneuver| maneuver.text)
        .collect()
}

#[test]
fn the_lift_bit_reads_off_an_access_edge_and_nothing_else() {
    let graph = test_graph::build(&split_station_spec(EXIT_ONLY_FLAG));
    assert!(graph.is_elevator_door(SPLIT_ELEVATOR_DOOR));
    assert!(!graph.is_elevator_door(SPLIT_EAST_DOOR));
    // A walking edge uses the top of the flags byte for other things.
    let mut spec = split_station_spec(EXIT_ONLY_FLAG);
    spec.edges[SPLIT_EAST_SIDEWALK].flags = ELEVATOR_FLAG;
    assert!(!test_graph::build(&spec).is_elevator_door(SPLIT_EAST_SIDEWALK));
}

#[test]
fn an_exit_only_door_goes_out_of_the_station_and_not_in() {
    let graph = test_graph::build(&split_station_spec(EXIT_ONLY_FLAG));
    let fields = fields_with(None, None);
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    let station = graph.node_a(SPLIT_EXIT_DOOR);
    let pavement = graph.node_b(SPLIT_EXIT_DOOR);
    assert!(network.transit_forward(SPLIT_EXIT_DOOR, station));
    assert!(!network.transit_forward(SPLIT_EXIT_DOOR, pavement));
    // A two-way stair is two edges, and the inward one is entered from the pavement only.
    assert!(!network.transit_forward(SPLIT_EAST_DOOR, graph.node_a(SPLIT_EAST_DOOR)));
    assert!(network.transit_forward(SPLIT_EAST_DOOR, graph.node_b(SPLIT_EAST_DOOR)));
}

// The graph is written by the tiler and read here; only this ties the two spellings together.
#[test]
fn the_door_bits_are_the_ones_the_tiler_writes() {
    let source = include_str!("../../../tiler/src/graph.rs");
    let bit_of = |name: &str| -> u8 {
        let prefix = format!("const {name}: u8 = 1 << ");
        let line = source
            .lines()
            .find_map(|line| line.trim().strip_prefix(prefix.as_str()))
            .unwrap_or_else(|| panic!("{name} is defined"));
        let shift: u8 = line.trim_end_matches(';').parse().expect("a shift");
        1 << shift
    };
    assert_eq!(bit_of("ACCESS_EXIT_ONLY"), EXIT_ONLY_FLAG);
    assert_eq!(bit_of("ACCESS_ENTRY_ONLY"), ENTRY_ONLY_FLAG);
    assert_eq!(bit_of("ACCESS_ELEVATOR"), ELEVATOR_FLAG);
}

#[test]
fn an_uptown_rider_crosses_to_the_uptown_door() {
    let graph = test_graph::build(&split_station_spec(EXIT_ONLY_FLAG));
    let fields = split_fields();
    // The nearest way in only reaches downtown, so an uptown rider must pay the crossing.
    let start = snap_at_node(&graph, SPLIT_WEST_CORNER, SPLIT_WEST_SIDEWALK);
    let dest = snap_along(&graph, SPLIT_NORTH_SIDEWALK, 0.9);
    let route = search(&graph, &fields, &start, &dest, &transit_weights()).expect("a ride");
    assert!(
        route
            .steps
            .iter()
            .any(|step| step.edge == SPLIT_UPTOWN_BOARD)
    );
    assert_eq!(doors_used(&route).first(), Some(&SPLIT_EAST_DOOR));
    assert!(has_kind(&route, EdgeKind::Crossing));
    assert_eq!(
        station_texts(&graph, &route).first().map(String::as_str),
        Some("Enter Bridge St by the stair on the east side of Flatbush Avenue")
    );
}

#[test]
fn an_exit_only_door_is_never_entered_though_it_is_nearest() {
    let fields = split_fields();
    let first_door = |exit_door_flags: u8| {
        let graph = test_graph::build(&split_station_spec(exit_door_flags));
        let start = snap_at_node(&graph, SPLIT_EAST_CORNER, SPLIT_EAST_SIDEWALK);
        let dest = snap_along(&graph, SPLIT_NORTH_SIDEWALK, 0.9);
        let route = search(&graph, &fields, &start, &dest, &transit_weights()).expect("a ride");
        doors_used(&route).first().copied()
    };
    assert_eq!(first_door(EXIT_ONLY_FLAG), Some(SPLIT_EAST_DOOR));
    // Opened inwards, the nearer stair is the one picked, so the bit alone kept the route off it.
    assert_eq!(first_door(ENTRY_ONLY_FLAG), Some(SPLIT_EXIT_DOOR));
}

#[test]
fn a_lift_is_named_as_one_going_in_and_coming_out() {
    let graph = test_graph::build(&split_station_spec(EXIT_ONLY_FLAG));
    let fields = split_fields();
    let start = snap_at_node(&graph, SPLIT_WEST_CORNER, SPLIT_WEST_SIDEWALK);
    let dest = snap_along(&graph, SPLIT_SOUTH_SIDEWALK, 0.9);
    let route = search(&graph, &fields, &start, &dest, &transit_weights()).expect("a ride");
    assert!(
        route
            .steps
            .iter()
            .any(|step| step.edge == SPLIT_DOWNTOWN_BOARD)
    );
    assert_eq!(doors_used(&route).first(), Some(&SPLIT_ELEVATOR_DOOR));
    let stations: Vec<Maneuver> = build_directions(&graph, &route, DirectionsOptions::default())
        .into_iter()
        .filter(|maneuver| maneuver.kind == ManeuverKind::Station)
        .collect();
    assert_eq!(
        texts(&stations),
        [
            "Enter Bridge St by the elevator on the west side of Flatbush Avenue",
            "Get off at Harbor St",
            "Exit Harbor St by the stair on the west side of Flatbush Avenue",
        ]
    );
    let doors: Vec<Option<Door>> = stations.iter().map(|maneuver| maneuver.door).collect();
    assert_eq!(doors, [Some(Door::Elevator), None, Some(Door::Stair)]);
}

#[test]
fn a_door_on_an_unnamed_street_names_the_station_alone() {
    let mut spec = split_station_spec(EXIT_ONLY_FLAG);
    spec.doors.clear();
    let graph = test_graph::build(&spec);
    let fields = split_fields();
    let start = snap_at_node(&graph, SPLIT_EAST_CORNER, SPLIT_EAST_SIDEWALK);
    let far_end = graph.node_b(SPLIT_NORTH_SIDEWALK);
    let dest = snap_at_node(&graph, far_end, SPLIT_NORTH_SIDEWALK);
    let route = search(&graph, &fields, &start, &dest, &transit_weights()).expect("a ride");
    assert_eq!(
        station_texts(&graph, &route).last().map(String::as_str),
        Some("Exit Vine St")
    );
}

const UNDERPASS_WEST_DOOR_NODE: usize = 0;
const UNDERPASS_EAST_DOOR_NODE: usize = 1;
const UNDERPASS_WEST_CORNER: usize = 2;
const UNDERPASS_NORTH_END: usize = 4;
const UNDERPASS_WEST_SIDEWALK: usize = 0;
const UNDERPASS_EAST_SIDEWALK: usize = 1;
const UNDERPASS_EAST_NORTH_SIDEWALK: usize = 2;
const UNDERPASS_CROSSING: usize = 3;
const UNDERPASS_WEST_DOOR: usize = 4;
const UNDERPASS_EAST_DOOR: usize = 6;
const UNDERPASS_TRANSFER: usize = 8;
const UNDERPASS_SOUTH_DOOR: usize = 9;

// The only crossing is 2 km away, so a single-node station would be a free underpass. The A runs
// from South St to Mid St, the B on from Mid St to North St.
fn underpass_graph() -> (Graph, RouteFields) {
    let (half, south, north) = (400, -20_000, 20_000);
    let nodes = [
        (-half, 0),
        (half, 0),
        (-half, south),
        (half, south),
        (half, north),
        (0, 0),
        (0, 0),
        (0, south),
        (0, south),
        (0, north),
        (0, north),
        (0, 0),
        (0, south),
        (0, 0),
        (0, north),
        (0, 0),
        (0, south),
        (0, 0),
        (0, north),
    ];
    let doors = |entry: u32, exit: u32, door: u32, name: u16| {
        let (from, to) = (nodes[entry as usize], nodes[door as usize]);
        let meters = units_to_meters(to.0 - from.0, to.1 - from.1);
        let seconds = (90.0 + meters / WALK_METERS_PER_SECOND).round() as u16;
        [
            flagged(
                link(entry, door, KIND_ACCESS, seconds, name),
                ENTRY_ONLY_FLAG,
            ),
            flagged(link(exit, door, KIND_ACCESS, seconds, name), EXIT_ONLY_FLAG),
        ]
    };
    let mut edges = vec![
        sided(link(2, 0, KIND_SIDEWALK, 0, 0), SIDE_WEST),
        sided(link(3, 1, KIND_SIDEWALK, 0, 0), SIDE_EAST),
        sided(link(1, 4, KIND_SIDEWALK, 0, 0), SIDE_EAST),
        link(2, 3, KIND_CROSSING, 0, 1),
    ];
    edges.extend(doors(5, 6, 0, 2));
    edges.extend(doors(5, 6, 1, 2));
    edges.push(station_turnback(5, 6, 2));
    // This door opens onto the crossing's corner, where the arriving step names no street.
    edges.extend(doors(7, 8, 3, 3));
    edges.push(station_turnback(7, 8, 3));
    edges.extend(doors(9, 10, 4, 4));
    edges.extend([
        station_turnback(9, 10, 4),
        link(7, 12, KIND_BOARD, 0, 5),
        link(16, 8, KIND_ACCESS, ALIGHT_SECONDS, NAME_NONE),
        link(12, 15, KIND_RIDE, RIDE_SECONDS, 5),
        link(5, 11, KIND_BOARD, 0, 5),
        link(15, 6, KIND_ACCESS, ALIGHT_SECONDS, NAME_NONE),
        link(5, 13, KIND_BOARD, 0, 8),
        link(17, 6, KIND_ACCESS, ALIGHT_SECONDS, NAME_NONE),
        link(13, 18, KIND_RIDE, RIDE_SECONDS, 8),
        link(9, 14, KIND_BOARD, 0, 8),
        link(18, 10, KIND_ACCESS, ALIGHT_SECONDS, NAME_NONE),
        stay_aboard(16, 12),
        stay_aboard(15, 11),
        stay_aboard(17, 13),
        stay_aboard(18, 14),
    ]);
    let door_streets = doors_onto_pavements(&edges);
    let names = [
        "FLATBUSH AVE",
        "FULTON ST",
        "Mid St",
        "South St",
        "North St",
        "A",
        "A line",
        "a",
        "B",
        "B line",
        "b",
    ];
    let (south_lane, north_lane) = (0x0303_0303, 0x0404_0404);
    let graph = test_graph::build(&GraphSpec {
        transit_routes: vec![line([0x00, 0x93, 0x3c], 5), line([0xff, 0x63, 0x19], 8)],
        board: boards(&[
            (15, south_lane, 0, 0),
            (18, south_lane, 0, 1),
            (20, north_lane, 1, 0),
            (23, north_lane, 1, 1),
        ]),
        ride: vec![(17, 0), (22, 1)],
        doors: door_streets,
        ..placed(&nodes, edges, &names)
    });
    let offsets: &[u32] = &[0, u32::from(RIDE_SECONDS)];
    let timetable = line_timetable(
        &[(south_lane, offsets), (north_lane, offsets)],
        SPLIT_HEADWAY,
        &departure_at(f64::from(FIRST_DEPARTURE)),
    );
    (graph, fields_with(None, Some(timetable)))
}

fn underpass_across(weights: &Weights) -> (Graph, RouteResult) {
    let (graph, fields) = underpass_graph();
    let start = snap_at_node(&graph, UNDERPASS_EAST_DOOR_NODE, UNDERPASS_EAST_SIDEWALK);
    let dest = snap_at_node(&graph, UNDERPASS_WEST_DOOR_NODE, UNDERPASS_WEST_SIDEWALK);
    let route = search(&graph, &fields, &start, &dest, weights).expect("a route");
    (graph, route)
}

fn underpass_up_the_line() -> (Graph, RouteResult) {
    let (graph, fields) = underpass_graph();
    let start = snap_at_node(&graph, UNDERPASS_WEST_CORNER, UNDERPASS_WEST_SIDEWALK);
    let dest = snap_at_node(&graph, UNDERPASS_NORTH_END, UNDERPASS_EAST_NORTH_SIDEWALK);
    let route = search(&graph, &fields, &start, &dest, &transit_weights()).expect("a ride");
    (graph, route)
}

#[test]
fn a_station_is_a_way_in_and_out_and_not_through_the_block() {
    let (graph, route) = underpass_across(&Weights {
        allow_transit: false,
        ..transit_weights()
    });
    let through_the_doors =
        graph.duration_seconds(UNDERPASS_EAST_DOOR) + graph.duration_seconds(UNDERPASS_WEST_DOOR);
    assert!(through_the_doors < route.travel_seconds / 4.0);
    assert!(doors_used(&route).is_empty());
    assert!(
        route
            .steps
            .iter()
            .any(|step| step.edge == UNDERPASS_CROSSING)
    );
}

#[test]
fn boarding_and_stepping_straight_off_is_not_a_way_through() {
    let (_, route) = underpass_across(&transit_weights());
    let rides: Vec<(Option<&str>, Option<&str>, u32)> = route
        .rides
        .iter()
        .map(|ride| {
            (
                ride.board_station.as_deref(),
                ride.alight_station.as_deref(),
                ride.stops,
            )
        })
        .collect();
    assert_eq!(rides, [(Some("South St"), Some("Mid St"), 1)]);
}

#[test]
fn a_change_of_train_crosses_from_the_exit_back_to_the_entry() {
    let (graph, route) = underpass_up_the_line();
    assert!(doors_used(&route).contains(&UNDERPASS_TRANSFER));
    assert_eq!(route.rides.len(), 2);
    // The step from exit to entry tells a reader nothing the "Change at" does not.
    assert_eq!(
        station_texts(&graph, &route),
        [
            "Enter South St by the stair on the east side of Flatbush Avenue",
            "Change at Mid St for the B",
            "Get off at North St",
            "Exit North St by the stair on the east side of Flatbush Avenue",
        ]
    );
}

#[test]
fn a_door_on_a_corner_is_named_by_its_own_street() {
    let (graph, route) = underpass_up_the_line();
    assert_eq!(
        graph.door_street(UNDERPASS_SOUTH_DOOR),
        Some(&DoorStreet {
            street: "FLATBUSH AVE".to_owned(),
            side: Some(Side::East),
        })
    );
    let door = route
        .steps
        .iter()
        .position(|step| step.edge == UNDERPASS_SOUTH_DOOR)
        .expect("the south door");
    assert_eq!(route.steps[door - 1].edge, UNDERPASS_CROSSING);
    assert_eq!(
        station_texts(&graph, &route).first().map(String::as_str),
        Some("Enter South St by the stair on the east side of Flatbush Avenue")
    );
}

#[test]
fn a_change_is_timed_to_the_half_minute() {
    assert_eq!(format_change_time(90.0), "~1½ min");
    assert_eq!(format_change_time(112.0), "~2 min");
    assert_eq!(format_change_time(20.0), "~½ min");
    assert_eq!(format_change_time(300.0), "~5 min");
}

// The cases of web/src/routing/route-drawing.test.ts.
#[test]
fn a_ride_through_a_station_draws_as_one_leg_with_a_dot_at_each_end() {
    let (graph, fields) = three_stop_graph();
    let start = snap_at_node(&graph, 0, 0);
    let dest = snap_at_node(&graph, 2, 1);
    let route = search(&graph, &fields, &start, &dest, &transit_weights()).expect("a ride");
    let drawing = build_drawing(&graph, &route, None, Theme::Light);
    let ridden = drawing
        .steps
        .iter()
        .filter(|step| matches!(step.mode, DrawMode::Ride(_)))
        .count();
    assert_eq!(ridden, 1);
    assert_eq!(drawing.stations.len(), 2);
    assert_ne!(drawing.stations[0].at, drawing.stations[1].at);
}

#[test]
fn a_change_inside_a_complex_is_one_connector_between_the_two_platforms_dots() {
    let (graph, fields) = complex_graph();
    let route = complex_route(&graph, &fields);
    assert_eq!(route.rides.len(), 2);
    let drawing = build_drawing(&graph, &route, None, Theme::Light);
    let connectors: Vec<&DrawStep> = drawing
        .steps
        .iter()
        .filter(|step| step.mode == DrawMode::Transfer)
        .collect();
    assert_eq!(connectors.len(), 1);
    // Both platforms keep their dot, since they are 145 m apart.
    assert_eq!(drawing.stations.len(), 4);
    let connector = connectors[0];
    let end = connector.lats.len() - 1;
    let alight = drawing.stations[1].at;
    let board = drawing.stations[2].at;
    assert_eq!(
        (connector.lats[0], connector.lngs[0]),
        (alight.lat, alight.lng)
    );
    assert_eq!(
        (connector.lats[end], connector.lngs[end]),
        (board.lat, board.lng)
    );
    assert_eq!(drawing.changes.len(), 1);
    assert!(drawing.changes[0].lng > alight.lng && drawing.changes[0].lng < board.lng);
    let first_ride = drawing
        .steps
        .iter()
        .position(|step| matches!(step.mode, DrawMode::Ride(_)))
        .expect("a ride");
    let last_ride = drawing
        .steps
        .iter()
        .rposition(|step| matches!(step.mode, DrawMode::Ride(_)))
        .expect("a ride");
    for step in &drawing.steps[first_ride + 1..last_ride] {
        if step.mode == DrawMode::Walk {
            assert_eq!(step.lats[0], step.lats[step.lats.len() - 1]);
            assert_eq!(step.lngs[0], step.lngs[step.lngs.len() - 1]);
        }
    }
}
