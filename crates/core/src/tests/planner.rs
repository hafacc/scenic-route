//! The planner's cards, the slider cache, the drag solver, the router's answers and the Google pins.

use std::collections::{HashMap, HashSet};
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use crate::alternatives::{
    DIFFERENT_METERS, FIXED_FACTORS, Plan, Planner, Pooled, Sampled, densify, line_distance_meters,
    project_route, select_cards, undominated,
};
use crate::calendar::{LocalClock, days_from_civil};
use crate::cost::{Factor, Weights, ferry_crossing_discount};
use crate::familiar::FamiliarField;
use crate::ferry::{EdgeSailings, FerryTimetable, Sailings};
use crate::graph::{EdgeKind, Graph, STAY_ABOARD_FLAG};
use crate::pollen::{PollenField, PollenWind, SLOTS};
use crate::pollen_wind::{WindKeep, WindKey};
use crate::route_cache::{CachedRoute, RouteCache};
use crate::router::{CityConfig, CityFeeds, DragEnd, Router};
use crate::search::{
    PricedSeconds, RouteFactors, RouteResult, RouteSolver, RouteStep, SearchLabels, TransitLeg,
    find_route, reverse_result,
};
use crate::shade::{SCHEDULE_BUCKETS, ShadeField};
use crate::snap::{LatLng, Snap, haversine_meters};
use crate::stepwise::run_to_end;
use crate::test_graph::{
    BoardSpec, DoorSpec, EdgeSpec, GraphSpec, KIND_ACCESS, KIND_BOARD, KIND_CROSSING, KIND_FERRY,
    KIND_LINK, KIND_RIDE, NAME_NONE, NodeSpec, RouteSpec, build,
};
use crate::transit::{Band, ResolvedLane, TransitTimetable};
use crate::walk::WALK_METERS_PER_SECOND;
use crate::waypoints::{MAX_WAYPOINTS, PROXY_WEIGHTS, Waypoint, plan_waypoints};

const SCALE: f64 = 1e-6;
const METERS_PER_DEGREE: f64 = 111_320.0;
const MAX_TREE_WEIGHT: f64 = 1.0;
const MAX_COMMERCIAL_WEIGHT: f64 = 1.0;
const MAX_INDUSTRIAL_WEIGHT: f64 = 5.0;
const MAX_TRANSIT_WEIGHT: f64 = 3.0;
const MAX_SHADE_WEIGHT: f64 = 1.0;
const MAX_SHELTER_WEIGHT: f64 = 1.0;

/// No weights, sheds allowed, the other switches as given.
fn gates(allow_ferries: bool, allow_transit: bool, allow_crossings: bool) -> Weights {
    Weights {
        allow_ferries,
        allow_transit,
        allow_sheds: true,
        allow_crossings,
        ..Weights::default()
    }
}

fn byte_of(fraction: f64) -> u8 {
    (fraction * 255.0).round().min(254.0) as u8
}

/// A node at these degrees from a zero origin.
fn node_at(lat: f64, lng: f64) -> NodeSpec {
    NodeSpec {
        qx: (lng / SCALE).round() as i32,
        qy: (lat / SCALE).round() as i32,
        component: 0,
    }
}

fn node_east_north(east: f64, north: f64) -> NodeSpec {
    node_at(north / METERS_PER_DEGREE, east / METERS_PER_DEGREE)
}

/// The graph with every edge as long as the ground between its ends.
fn measured(mut spec: GraphSpec) -> Graph {
    let position = |node: u32| {
        let node = spec.nodes[node as usize];
        (
            spec.origin_lat + f64::from(node.qy) * spec.scale,
            spec.origin_lng + f64::from(node.qx) * spec.scale,
        )
    };
    let lengths: Vec<f32> = spec
        .edges
        .iter()
        .map(|edge| {
            let ((lat_a, lng_a), (lat_b, lng_b)) = (position(edge.a), position(edge.b));
            haversine_meters(lat_a, lng_a, lat_b, lng_b) as f32
        })
        .collect();
    for (edge, length) in spec.edges.iter_mut().zip(lengths) {
        edge.length = length;
    }
    build(&spec)
}

fn equatorial(nodes: Vec<NodeSpec>, edges: Vec<EdgeSpec>) -> Graph {
    measured(GraphSpec {
        origin_lng: 0.0,
        origin_lat: 0.0,
        nodes,
        edges,
        ..GraphSpec::default()
    })
}

fn walk(a: u32, b: u32) -> EdgeSpec {
    EdgeSpec::walk(a, b, 0.0)
}

fn leafy(a: u32, b: u32, cover: f64) -> EdgeSpec {
    EdgeSpec {
        cover: byte_of(cover),
        ..walk(a, b)
    }
}

fn router_over(graph: Graph) -> Router {
    Router::new(graph, CityConfig::default(), CityFeeds::default())
}

fn snap_at(graph: &Graph, node: usize, edge: usize) -> Snap {
    Snap {
        edge,
        meters_from_a: if graph.node_a(edge) == node {
            0.0
        } else {
            graph.length(edge)
        },
        point: LatLng {
            lat: graph.node_lat(node),
            lng: graph.node_lng(node),
        },
        distance_meters: 0.0,
        component: 0,
    }
}

/// A fresh A* with no network estimate, the oracle the router's own answers are held to.
fn search(router: &Router, start: &Snap, dest: &Snap, weights: &Weights) -> Option<RouteResult> {
    let mut labels = SearchLabels::new(router.graph().node_count());
    find_route(&router.network(), start, dest, weights, &mut labels, None)
}

fn signature(result: Option<&RouteResult>) -> Vec<(usize, bool)> {
    result.map_or_else(Vec::new, |result| {
        result
            .steps
            .iter()
            .map(|step| (step.edge, step.forward))
            .collect()
    })
}

fn clock() -> LocalClock {
    LocalClock {
        year: 2026,
        month: 6,
        day: 21,
        seconds_of_day: 12 * 3600,
        epoch_ms: days_from_civil(2026, 6, 21) * 86_400_000 + 16 * 3_600_000,
    }
}

/// A route of one sidewalk step along the given line, for the planner and cache to judge.
fn fabricated(edge: usize, travel_seconds: f64, lats: Vec<f64>, lngs: Vec<f64>) -> RouteResult {
    let end = Snap {
        edge,
        meters_from_a: 0.0,
        point: LatLng { lat: 0.0, lng: 0.0 },
        distance_meters: 0.0,
        component: 0,
    };
    RouteResult {
        lats,
        lngs,
        steps: vec![RouteStep {
            edge,
            forward: true,
            kind: EdgeKind::Sidewalk,
            side: None,
            name: None,
            cover: 0.0,
            length_meters: 0.0,
        }],
        cost: 0.0,
        length_meters: 0.0,
        walk_meters: 0.0,
        travel_seconds,
        transit_seconds: 0.0,
        rides: Vec::new(),
        ferries: Vec::new(),
        factors: RouteFactors::default(),
        familiar: 0.0,
        sheds: 0.0,
        factor_seconds: RouteFactors::default(),
        priced_seconds: PricedSeconds::default(),
        start: end,
        dest: end,
    }
}

const CACHE_START: Snap = Snap {
    edge: 0,
    meters_from_a: 0.0,
    point: LatLng { lat: 0.0, lng: 0.0 },
    distance_meters: 0.0,
    component: 0,
};
const CACHE_DEST: Snap = Snap {
    edge: 1,
    meters_from_a: 5.0,
    ..CACHE_START
};

fn slider_weights(tree: f64, ferry: f64, allow_ferries: bool) -> Weights {
    Weights {
        tree,
        ferry,
        ..gates(allow_ferries, true, false)
    }
}

/// The stub search's path: piecewise-constant in each weight, with thresholds at 0.5.
fn chosen_path(weights: &Weights) -> usize {
    if !weights.allow_ferries {
        0
    } else if weights.ferry > 0.5 {
        2
    } else if weights.tree > 0.5 {
        1
    } else {
        0
    }
}

#[derive(Default)]
struct StubbedCache {
    cache: RouteCache,
    calls: usize,
}

impl StubbedCache {
    fn route(&mut self, weights: &Weights) -> CachedRoute {
        let calls = &mut self.calls;
        self.cache
            .route(&CACHE_START, &CACHE_DEST, weights, |quantized| {
                *calls += 1;
                Some(fabricated(
                    chosen_path(quantized),
                    0.0,
                    Vec::new(),
                    Vec::new(),
                ))
            })
    }
}

#[test]
fn the_cache_never_answers_other_than_a_fresh_search() {
    let mut stubbed = StubbedCache::default();
    let sequence = [
        (0.0, 0.1, true),
        (0.2, 0.1, true),
        (0.6, 0.1, true),
        (1.0, 0.1, true),
        (1.0, 0.4, true),
        (1.0, 0.8, true),
        (0.6, 0.8, true),
        (0.0, 0.8, true),
        (0.0, 0.8, false),
        (0.0, 0.8, false),
        (0.6, 0.1, true),
        (0.6, 0.1, true),
        (1.0, 0.8, true),
        (0.0, 0.1, true),
    ];
    let mut previous = None;
    for (tree, ferry, allow) in sequence {
        let weights = slider_weights(tree, ferry, allow);
        let cached = stubbed.route(&weights);
        let expected = chosen_path(&weights);
        assert_eq!(signature(cached.result.as_ref()), vec![(expected, true)]);
        if let Some(previous) = previous {
            assert_eq!(cached.changed, expected != previous);
        }
        previous = Some(expected);
    }
}

#[test]
fn a_bracketed_slider_value_runs_no_search() {
    let mut stubbed = StubbedCache::default();
    stubbed.route(&slider_weights(0.6, 0.1, true));
    stubbed.route(&slider_weights(1.0, 0.1, true));
    stubbed.route(&slider_weights(0.8, 0.1, true));
    assert_eq!(stubbed.calls, 2);
}

#[test]
fn switching_sliders_drops_the_old_range() {
    let mut stubbed = StubbedCache::default();
    stubbed.route(&slider_weights(0.6, 0.1, true));
    stubbed.route(&slider_weights(1.0, 0.1, true));
    stubbed.route(&slider_weights(1.0, 0.8, true));
    stubbed.route(&slider_weights(1.0, 0.8, true));
    assert_eq!(stubbed.calls, 3);
    stubbed.route(&slider_weights(0.6, 0.8, true));
    assert_eq!(stubbed.calls, 4);
}

#[test]
fn every_slider_weight_reaches_the_search() {
    let mut stubbed = StubbedCache::default();
    let base = slider_weights(0.2, 0.1, true);
    stubbed.route(&base);
    for factor in [
        Factor::Tree,
        Factor::Ferry,
        Factor::Landmark,
        Factor::Art,
        Factor::Highway,
        Factor::Hill,
        Factor::Commercial,
        Factor::Industrial,
        Factor::Historic,
        Factor::Shade,
        Factor::Shelter,
    ] {
        stubbed.calls = 0;
        let mut moved = base;
        moved.set(factor, 0.7);
        stubbed.route(&moved);
        assert_eq!(stubbed.calls, 1, "{factor:?}");
        stubbed.route(&base);
    }
}

#[test]
fn flipping_any_switch_reaches_the_search() {
    let switches: [fn(&mut Weights) -> &mut bool; 4] = [
        |weights| &mut weights.allow_sheds,
        |weights| &mut weights.allow_ferries,
        |weights| &mut weights.allow_crossings,
        |weights| &mut weights.allow_transit,
    ];
    for switch in switches {
        let mut stubbed = StubbedCache::default();
        let base = slider_weights(0.2, 0.2, true);
        stubbed.route(&base);
        let mut flipped = base;
        *switch(&mut flipped) = !*switch(&mut flipped);
        stubbed.route(&flipped);
        assert_eq!(stubbed.calls, 2);
    }
}

const CORRIDOR_NAMES: [&str; 4] = ["direct", "canopy", "deep", "shops"];

/// Four parallel corridors: direct wins at zero, deep canopy at full weight, shallow canopy for
/// t in (0.10, 0.51); shops must out-score deep canopy, else it is dominated and no card at all.
struct Corridors {
    router: Router,
    start: Snap,
    dest: Snap,
    corridor_of_edge: HashMap<usize, usize>,
}

impl Corridors {
    fn new() -> Self {
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        let mut corridor_of_edge = HashMap::new();
        for (corridor, lat) in [0.0, 0.002, 0.004, 0.008].into_iter().enumerate() {
            let first = nodes.len() as u32;
            for column in 0..5 {
                nodes.push(node_at(lat, f64::from(column) * 0.004));
            }
            for column in 0..4 {
                let along = walk(first + column, first + column + 1);
                corridor_of_edge.insert(edges.len(), corridor);
                edges.push(match corridor {
                    0 => EdgeSpec {
                        industrial: byte_of(0.4),
                        ..along
                    },
                    1 => leafy(along.a, along.b, 0.45),
                    2 => leafy(along.a, along.b, 0.9),
                    _ => EdgeSpec {
                        commercial: byte_of(1.0),
                        ..along
                    },
                });
            }
            if corridor > 0 {
                corridor_of_edge.insert(edges.len(), corridor);
                edges.push(walk(0, first));
                corridor_of_edge.insert(edges.len(), corridor);
                edges.push(walk(4, first + 4));
            }
        }
        let graph = equatorial(nodes, edges);
        let start = snap_at(&graph, 0, 0);
        let dest = snap_at(&graph, 4, 3);
        Self {
            router: router_over(graph),
            start,
            dest,
            corridor_of_edge,
        }
    }

    fn corridor_of(&self, result: &RouteResult) -> &'static str {
        result
            .steps
            .iter()
            .map(|step| self.corridor_of_edge[&step.edge])
            .find(|&corridor| corridor > 0)
            .map_or("direct", |corridor| CORRIDOR_NAMES[corridor])
    }

    fn search(&self, weights: &Weights) -> RouteResult {
        search(&self.router, &self.start, &self.dest, weights).expect("the corridors connect")
    }

    fn plan(&mut self, weights: &Weights, preview: &mut dyn FnMut(&RouteResult)) -> Plan {
        let (start, dest) = (self.start, self.dest);
        run_to_end(self.router.plan_routes(&start, &dest, weights, preview))
    }

    fn corridors(&self, plan: &Plan) -> Vec<&'static str> {
        plan.routes
            .iter()
            .map(|route| self.corridor_of(&route.result))
            .collect()
    }
}

fn lens_scaled(scale: f64) -> Weights {
    Weights {
        tree: MAX_TREE_WEIGHT * scale,
        commercial: MAX_COMMERCIAL_WEIGHT * scale,
        industrial: MAX_INDUSTRIAL_WEIGHT * scale,
        ..gates(false, true, false)
    }
}

fn tree_lens() -> Weights {
    Weights {
        tree: MAX_TREE_WEIGHT,
        ..gates(false, true, false)
    }
}

#[test]
fn each_corridor_wins_where_it_was_designed_to() {
    let corridors = Corridors::new();
    let corridor_at = |scale| corridors.corridor_of(&corridors.search(&lens_scaled(scale)));
    assert_eq!(corridor_at(0.0), "direct");
    assert_eq!(corridor_at(0.05), "direct");
    assert_eq!(corridor_at(0.3), "canopy");
    assert_eq!(corridor_at(0.8), "deep");
    assert_eq!(corridor_at(1.0), "deep");
}

/// A straight route east along a latitude; at the equator its degrees read as meters without projection.
fn along_latitude(lat: f64, east: f64) -> RouteResult {
    fabricated(0, 0.0, vec![lat, lat], vec![0.0, east])
}

fn sampled(result: &RouteResult, reference_lat: f64) -> Sampled {
    let line = project_route(result, reference_lat);
    let samples = densify(&line);
    Sampled { line, samples }
}

fn apart(left: &RouteResult, right: &RouteResult) -> f64 {
    let reference_lat = left.lats[0];
    line_distance_meters(
        &sampled(left, reference_lat),
        &sampled(right, reference_lat),
        f64::INFINITY,
    )
}

#[test]
fn two_routes_are_as_far_apart_as_the_ground_between_them() {
    let corridors = Corridors::new();
    let direct = corridors.search(&lens_scaled(0.0));
    let deep = corridors.search(&lens_scaled(1.0));
    assert!(apart(&direct, &direct).abs() < 1e-9);
    assert!(apart(&direct, &deep) > DIFFERENT_METERS);
    assert!((apart(&along_latitude(0.0, 0.01), &along_latitude(0.0009, 0.01)) - 100.0).abs() < 0.5);
    // Unlike a Jaccard, which saturates at 1.
    assert!(apart(&along_latitude(0.0, 0.01), &along_latitude(0.05, 0.01)) > 5000.0);
}

#[test]
fn opposite_sidewalks_of_one_street_are_one_walk() {
    let across = apart(&along_latitude(0.0, 0.01), &along_latitude(0.00018, 0.01));
    assert!((across - 20.0).abs() < 0.5, "{across}");
    assert!(across < DIFFERENT_METERS / 2.0);
}

#[test]
fn the_plan_previews_the_lens_route_and_finds_the_band_corridor() {
    let mut corridors = Corridors::new();
    let mut previews = Vec::new();
    let plan = corridors.plan(&lens_scaled(1.0), &mut |route| previews.push(route.clone()));
    assert_eq!(previews.len(), 1);
    assert_eq!(corridors.corridor_of(&previews[0]), "deep");
    assert!(corridors.corridors(&plan).contains(&"canopy"));
}

#[test]
fn dropping_a_factor_finds_the_route_only_it_was_hiding() {
    let mut corridors = Corridors::new();
    let plan = corridors.plan(&lens_scaled(1.0), &mut |_| {});
    let mut found = corridors.corridors(&plan);
    found.sort_unstable();
    assert_eq!(found, ["canopy", "deep", "direct", "shops"]);
}

#[test]
fn a_plan_stays_inside_its_search_budget() {
    let mut corridors = Corridors::new();
    let plan = corridors.plan(&lens_scaled(1.0), &mut |_| {});
    // 1 max + 1 fastest + 4 sweep + 4 bisection + 3 drops.
    assert_eq!(plan.searches, 13);
}

#[test]
fn cards_run_from_most_scenic_to_the_direct_walk_and_all_differ() {
    let mut corridors = Corridors::new();
    let plan = corridors.plan(&lens_scaled(1.0), &mut |_| {});
    let found = corridors.corridors(&plan);
    assert_eq!(found.len(), 4);
    assert!(found.contains(&"deep"));
    // Shops leads on score although the full weights chose the deep canopy.
    assert_eq!(found[0], "shops");
    assert_eq!(found[3], "direct");
    let scores: Vec<f64> = plan.routes.iter().map(|route| route.order_score).collect();
    assert!(
        scores.windows(2).all(|pair| pair[0] >= pair[1]),
        "{scores:?}"
    );
    for (index, left) in plan.routes.iter().enumerate() {
        for right in &plan.routes[index + 1..] {
            assert!(apart(&left.result, &right.result) >= DIFFERENT_METERS);
        }
    }
}

#[test]
fn a_one_factor_plan_stops_short_rather_than_repeat_a_route() {
    let mut corridors = Corridors::new();
    let plan = corridors.plan(&tree_lens(), &mut |_| {});
    assert!((2..4).contains(&plan.routes.len()), "{}", plan.routes.len());
    assert!(plan.routes.iter().all(|route| route.color_factor.is_none()));
}

#[test]
fn the_score_and_color_say_what_a_card_has() {
    let mut corridors = Corridors::new();
    let plan = corridors.plan(&lens_scaled(1.0), &mut |_| {});
    let card = |name: &str| {
        plan.routes
            .iter()
            .find(|route| corridors.corridor_of(&route.result) == name)
            .expect("every corridor is a card")
    };
    assert!(card("direct").scenic_score.abs() < 1e-5);
    assert!(card("deep").scenic_score > card("canopy").scenic_score);
    assert!(card("deep").scenic_score > 0.5);
    assert_eq!(card("deep").color_factor, Some(Factor::Tree));
    assert_eq!(card("shops").color_factor, Some(Factor::Commercial));
    assert_eq!(card("direct").color_factor, None);
    let best = |factor| {
        let (_, index) = plan
            .best_by_factor
            .iter()
            .find(|(scored, _)| *scored == factor)
            .expect("the factor is scored");
        corridors.corridor_of(&plan.routes[*index].result)
    };
    assert_eq!(best(Factor::Tree), "deep");
    assert_eq!(best(Factor::Commercial), "shops");
}

#[test]
fn a_dropped_factor_is_never_bisected() {
    let mut corridors = Corridors::new();
    let plan = corridors.plan(
        &Weights {
            industrial: MAX_INDUSTRIAL_WEIGHT,
            ..tree_lens()
        },
        &mut |_| {},
    );
    // 1 max + 1 fastest + 4 sweep + 4 bisection + 2 drops: nothing between a drop and full weight.
    assert!(plan.searches <= 12, "{}", plan.searches);
    assert!(plan.routes.len() < 4);
}

#[test]
fn a_search_that_finds_nothing_plans_nothing() {
    let graph = equatorial(
        vec![
            node_at(0.0, 0.0),
            node_at(0.0, 0.001),
            NodeSpec {
                component: 1,
                ..node_at(0.01, 0.0)
            },
            NodeSpec {
                component: 1,
                ..node_at(0.01, 0.001)
            },
        ],
        vec![walk(0, 1), walk(2, 3)],
    );
    let (start, dest) = (snap_at(&graph, 0, 0), snap_at(&graph, 2, 1));
    let plan =
        run_to_end(router_over(graph).plan_routes(&start, &dest, &lens_scaled(1.0), &mut |_| {}));
    assert!(plan.routes.is_empty());
    assert_eq!(plan.searches, 1);
}

#[test]
fn a_tree_lens_that_rides_nothing_asks_for_no_walk() {
    let mut corridors = Corridors::new();
    let plan = corridors.plan(&tree_lens(), &mut |_| {});
    // 1 max + 1 fastest + 4 sweep + 4 bisection; the drop is the fastest again, and no walk or surface search.
    assert_eq!(plan.searches, 10);
}

/// Two routes 0.02 degrees east whose halves run this many meters north; all tree, so neither is dominated.
fn two_halves(
    edge: usize,
    travel_seconds: f64,
    first_north: f64,
    second_north: f64,
) -> RouteResult {
    let degrees = |meters: f64| meters / METERS_PER_DEGREE;
    let mut route = fabricated(
        edge,
        travel_seconds,
        vec![
            degrees(first_north),
            degrees(first_north),
            degrees(second_north),
            degrees(second_north),
        ],
        vec![0.0, 0.01, 0.01, 0.02],
    );
    route.factors.tree = 1.0;
    route.factor_seconds.tree = travel_seconds;
    route
}

/// The route with this many train legs; the planner counts legs, not lines.
fn riding(mut route: RouteResult, legs: usize) -> RouteResult {
    route.rides = vec![
        TransitLeg {
            route: None,
            board_station: None,
            alight_station: None,
            stops: 0,
            wait_seconds: 0.0,
            ride_seconds: 0.0,
            departure_seconds: None,
        };
        legs
    ];
    route
}

fn tree_walk(edge: usize, travel_seconds: f64, tree_seconds: f64, north: f64) -> RouteResult {
    let mut route = two_halves(edge, travel_seconds, north, north);
    route.factors.tree = tree_seconds / travel_seconds;
    route.factor_seconds.tree = tree_seconds;
    route
}

/// The cards a plan offers over these routes, the first being the lens's own.
fn plan_over_pool(routes: Vec<RouteResult>, weights: &Weights) -> Plan {
    let reference_lat = routes[0].lats[0];
    let mut planner = Planner::default();
    planner.pool.extend(routes.into_iter().map(|result| Pooled {
        sampled: sampled(&result, reference_lat),
        ride_signature: (result.rides.len(), result.ferries.len()),
        result,
    }));
    let backed_off: Vec<Factor> = Factor::BY_KEY
        .into_iter()
        .filter(|factor| !FIXED_FACTORS.contains(factor) && weights.get(*factor) != 0.0)
        .collect();
    planner.finish(weights, 0, &backed_off, &HashMap::new())
}

fn edges_of(plan: &Plan) -> Vec<usize> {
    let mut edges: Vec<usize> = plan
        .routes
        .iter()
        .map(|route| route.result.steps[0].edge)
        .collect();
    edges.sort_unstable();
    edges
}

#[test]
fn the_score_is_time_on_a_factor_not_its_share() {
    let wholly = tree_walk(1, 600.0, 600.0, 0.0);
    let longer = tree_walk(2, 1800.0, 900.0, 1000.0);
    assert!(wholly.factors.tree > longer.factors.tree);
    let plan = plan_over_pool(vec![wholly, longer], &tree_lens());
    assert_eq!(edges_of(&plan), [1, 2]);
    assert_eq!(plan.routes[0].result.steps[0].edge, 2);
    assert!(plan.routes[0].scenic_score > plan.routes[1].scenic_score);
}

#[test]
fn the_cards_are_the_best_set_not_the_one_furthest_first_builds() {
    let max_scenic = two_halves(1, 600.0, 0.0, 0.0);
    let far = two_halves(2, 500.0, 1000.0, 1000.0);
    let pair = [
        two_halves(3, 700.0, 920.0, 1000.0),
        two_halves(4, 800.0, 1000.0, 912.0),
    ];
    assert!(apart(&far, &max_scenic) > apart(&pair[0], &max_scenic));
    assert!(apart(&far, &pair[0]) < DIFFERENT_METERS);
    assert!(apart(&far, &pair[1]) < DIFFERENT_METERS);
    assert!(apart(&pair[0], &pair[1]) > DIFFERENT_METERS);
    let [first, second] = pair;
    let plan = plan_over_pool(vec![max_scenic, far, first, second], &tree_lens());
    assert_eq!(edges_of(&plan), [1, 3, 4]);
}

#[test]
fn no_set_whose_closest_pair_is_under_the_floor_is_offered() {
    let max_scenic = two_halves(1, 600.0, 0.0, 0.0);
    let far = two_halves(2, 500.0, 1000.0, 1000.0);
    let near = [
        two_halves(3, 700.0, 960.0, 1000.0),
        two_halves(4, 800.0, 1000.0, 980.0),
    ];
    assert!(apart(&near[0], &near[1]) < DIFFERENT_METERS);
    let [first, second] = near;
    let plan = plan_over_pool(vec![max_scenic, far, first, second], &tree_lens());
    assert_eq!(edges_of(&plan), [1, 2]);
}

#[test]
fn a_ride_is_a_different_card_from_the_walk_beside_it() {
    let walk = two_halves(1, 900.0, 0.0, 0.0);
    let rail = riding(two_halves(2, 600.0, 10.0, 10.0), 1);
    assert!(apart(&walk, &rail) < DIFFERENT_METERS);
    assert_eq!(
        edges_of(&plan_over_pool(vec![walk, rail], &tree_lens())),
        [1, 2]
    );
}

#[test]
fn two_lines_over_the_same_ground_are_one_card() {
    let express = riding(two_halves(1, 600.0, 0.0, 0.0), 1);
    let local = riding(two_halves(2, 700.0, 10.0, 10.0), 1);
    assert!(apart(&express, &local) < DIFFERENT_METERS);
    assert_eq!(
        edges_of(&plan_over_pool(vec![express, local], &tree_lens())),
        [1]
    );
}

#[test]
fn one_ride_is_a_different_card_from_two() {
    let through = riding(two_halves(1, 600.0, 0.0, 0.0), 1);
    let connection = riding(two_halves(2, 700.0, 10.0, 10.0), 2);
    assert!(apart(&through, &connection) < DIFFERENT_METERS);
    assert_eq!(
        edges_of(&plan_over_pool(vec![through, connection], &tree_lens())),
        [1, 2]
    );
}

#[test]
fn a_trip_beaten_on_time_and_scenery_is_no_card() {
    let minutes = |count: f64| count * 60.0;
    let plan = plan_over_pool(
        vec![
            tree_walk(1, minutes(46.0), minutes(25.0), 0.0),
            tree_walk(2, minutes(49.0), minutes(33.0), 200.0),
            tree_walk(3, minutes(53.0), minutes(37.0), 400.0),
            riding(tree_walk(4, minutes(54.0), minutes(6.0), 600.0), 1),
        ],
        &tree_lens(),
    );
    assert_eq!(edges_of(&plan), [1, 2, 3]);
}

#[test]
fn the_quickest_trip_is_a_card_with_no_scenery() {
    let minutes = |count: f64| count * 60.0;
    let plan = plan_over_pool(
        vec![
            tree_walk(1, minutes(53.0), minutes(37.0), 0.0),
            tree_walk(2, minutes(49.0), minutes(33.0), 200.0),
            tree_walk(3, minutes(46.0), minutes(25.0), 400.0),
            riding(tree_walk(4, minutes(30.0), 0.0, 600.0), 1),
        ],
        &tree_lens(),
    );
    assert_eq!(edges_of(&plan), [1, 2, 3, 4]);
}

#[test]
fn a_slower_trip_worth_more_is_a_card_and_leads() {
    // Rain prices shelter, which a ride has all of.
    let sheltered = |edge, travel_seconds, shelter_seconds, north| {
        let mut route = two_halves(edge, travel_seconds, north, north);
        route.factors = RouteFactors {
            shelter: shelter_seconds / travel_seconds,
            ..RouteFactors::default()
        };
        route.factor_seconds = RouteFactors {
            shelter: shelter_seconds,
            ..RouteFactors::default()
        };
        route
    };
    let ride = riding(sheltered(1, 1500.0, 1500.0, 400.0), 1);
    let walk = sheltered(2, 1200.0, 0.0, 0.0);
    let plan = plan_over_pool(
        vec![ride, walk],
        &Weights {
            shelter: MAX_SHELTER_WEIGHT,
            ..gates(false, true, false)
        },
    );
    assert_eq!(edges_of(&plan), [1, 2]);
    assert_eq!(plan.routes[0].result.steps[0].edge, 1);
}

#[test]
fn a_trip_only_the_lens_shade_favors_is_a_card() {
    // The shady walk is slower and has fewer trees, but the lens asks for shade.
    let shaded = |edge, travel_seconds, tree_seconds, sun_seconds, north| {
        let mut route = tree_walk(edge, travel_seconds, tree_seconds, north);
        route.priced_seconds.shade = sun_seconds;
        route
    };
    let sunny = shaded(1, 1200.0, 600.0, 900.0, 0.0);
    let shady = shaded(2, 1300.0, 500.0, -900.0, 400.0);
    let weights = Weights {
        shade: -MAX_SHADE_WEIGHT,
        ..tree_lens()
    };
    assert_eq!(
        edges_of(&plan_over_pool(vec![sunny, shady], &weights)),
        [1, 2]
    );
}

#[test]
fn cards_read_by_score_then_shortest_first() {
    let weights = Weights {
        industrial: MAX_INDUSTRIAL_WEIGHT,
        ..tree_lens()
    };
    let slow_scenic = tree_walk(1, 900.0, 900.0, 0.0);
    let quick_bare = tree_walk(2, 300.0, 100.0, 1000.0);
    let plan = plan_over_pool(vec![quick_bare, slow_scenic], &weights);
    assert_eq!(plan.routes[0].result.steps[0].edge, 1);

    // Equal scenery; the quick one passes industry, so the slow one is not dominated.
    let slow = tree_walk(1, 900.0, 300.0, 0.0);
    let mut quick = tree_walk(2, 300.0, 300.0, 1000.0);
    quick.factor_seconds.industrial = 100.0;
    let plan = plan_over_pool(vec![slow, quick], &weights);
    assert_eq!(edges_of(&plan), [1, 2]);
    assert_eq!(plan.routes[0].result.steps[0].edge, 2);
}

/// A tree walk with this many priced seconds on streets in this device's history.
fn remembered(
    edge: usize,
    travel_seconds: f64,
    tree_seconds: f64,
    familiar_seconds: f64,
    north: f64,
) -> RouteResult {
    let mut route = tree_walk(edge, travel_seconds, tree_seconds, north);
    route.priced_seconds.familiar = familiar_seconds;
    route
}

fn first_edge(plan: &Plan) -> usize {
    plan.routes[0].result.steps[0].edge
}

#[test]
fn a_history_route_leads_when_history_outweighs_the_scenery_gap() {
    let weights = Weights {
        familiar: 1.0,
        ..tree_lens()
    };
    let leafy = || remembered(1, 1000.0, 500.0, 0.0, 0.0);
    let leading = plan_over_pool(
        vec![leafy(), remembered(2, 1000.0, 300.0, 250.0, 400.0)],
        &weights,
    );
    assert_eq!(edges_of(&leading), [1, 2]);
    assert_eq!(first_edge(&leading), 2);
    assert!(leading.routes[0].scenic_score < leading.routes[1].scenic_score);
    let trailing = plan_over_pool(
        vec![leafy(), remembered(2, 1000.0, 300.0, 150.0, 400.0)],
        &weights,
    );
    assert_eq!(first_edge(&trailing), 1);

    // Preferring new streets takes the same seconds off.
    let avoiding = Weights {
        familiar: -1.0,
        ..tree_lens()
    };
    let plan = plan_over_pool(
        vec![
            remembered(1, 1000.0, 500.0, 250.0, 0.0),
            remembered(2, 900.0, 300.0, 0.0, 400.0),
        ],
        &avoiding,
    );
    assert_eq!(first_edge(&plan), 2);
}

#[test]
fn hills_and_shade_place_a_card_but_the_price_of_a_ride_does_not() {
    let weights = Weights {
        hill: 2.0,
        shade: -MAX_SHADE_WEIGHT,
        transit: MAX_TRANSIT_WEIGHT,
        ..tree_lens()
    };
    let mut hilly = tree_walk(1, 1000.0, 500.0, 0.0);
    hilly.priced_seconds.hill = 150.0;
    let flat = tree_walk(2, 1000.0, 300.0, 400.0);
    let mut shady = tree_walk(3, 1000.0, 100.0, 800.0);
    shady.priced_seconds.shade = -250.0;
    let mut ride = riding(tree_walk(4, 600.0, 400.0, 1200.0), 1);
    ride.transit_seconds = 500.0;
    let plan = plan_over_pool(vec![hilly, flat, shady, ride], &weights);
    let order: Vec<(usize, f64)> = plan
        .routes
        .iter()
        .map(|route| (route.result.steps[0].edge, route.order_score))
        .collect();
    assert_eq!(order, [(4, 400.0), (3, 350.0), (2, 300.0), (1, 200.0)]);
}

#[test]
fn a_leafier_walk_through_history_lists_above_a_short_ride_past_less_traffic() {
    let weights = Weights {
        familiar: 1.0,
        highway: 3.0,
        transit: 3.0,
        ..tree_lens()
    };
    let mut walk = remembered(1, 2136.0, 329.0, 508.0, 0.0);
    walk.factor_seconds.highway = 340.0;
    let mut ride = riding(remembered(2, 800.0, 52.0, 24.0, 400.0), 1);
    ride.factor_seconds.highway = 48.0;
    ride.transit_seconds = 240.0;
    // Counted against the walk, its 1020 of traffic to the ride's 144 would put the ride first.
    let plan = plan_over_pool(vec![walk, ride], &weights);
    let order: Vec<(usize, f64)> = plan
        .routes
        .iter()
        .map(|route| (route.result.steps[0].edge, route.order_score))
        .collect();
    assert_eq!(order, [(1, 837.0), (2, 76.0)]);
}

#[test]
fn history_shade_and_hills_never_color_a_card() {
    let weights = Weights {
        familiar: 1.0,
        shade: 1.0,
        hill: 2.0,
        historic: 1.0,
        ..tree_lens()
    };
    let plain = tree_walk(1, 1000.0, 300.0, 0.0);
    let mut sunny = remembered(2, 1000.0, 300.0, 400.0, 400.0);
    sunny.factors.shade = 1.0;
    sunny.factors.hill = 1.0;
    sunny.priced_seconds.shade = 900.0;
    let plan = plan_over_pool(vec![plain, sunny], &weights);
    assert_eq!(edges_of(&plan), [1, 2]);
    assert!(plan.routes.iter().all(|route| route.color_factor.is_none()));
    let scored: Vec<Factor> = plan
        .best_by_factor
        .iter()
        .map(|&(factor, _)| factor)
        .collect();
    assert_eq!(scored, [Factor::Historic, Factor::Tree]);
}

/// A straight walk (edges 0 and 1) and a longer way round to its north (edges 2 to 4).
fn way_round(straight: impl Fn(EdgeSpec) -> EdgeSpec) -> (Router, Snap, Snap) {
    let graph = equatorial(
        [
            (0.0, 0.0),
            (1000.0, 0.0),
            (2000.0, 0.0),
            (500.0, 300.0),
            (1500.0, 300.0),
        ]
        .into_iter()
        .map(|(east, north)| node_east_north(east, north))
        .collect(),
        vec![
            straight(walk(0, 1)),
            straight(walk(1, 2)),
            walk(0, 3),
            walk(3, 4),
            walk(4, 2),
        ],
    );
    let (start, dest) = (snap_at(&graph, 0, 0), snap_at(&graph, 2, 1));
    (router_over(graph), start, dest)
}

#[test]
fn the_back_off_lowers_shade_hills_and_history() {
    let flat = |edge| edge;
    // A 10% descent walks as fast as the flat, so only the hill price tells the two ways apart.
    let (hilly, start, dest) = way_round(|edge| EdgeSpec {
        descent: 73,
        ..edge
    });
    let (mut sunlit, _, _) = way_round(flat);
    sunlit.fields.shade = Some(ShadeField {
        rows: vec![vec![64, 64, -64, -64, -64]],
        bin_a: vec![Some(0); SCHEDULE_BUCKETS],
        bin_b: vec![0; SCHEDULE_BUCKETS],
        weight_a: vec![1.0 / 128.0; SCHEDULE_BUCKETS],
        weight_b: vec![0.0; SCHEDULE_BUCKETS],
        blended: vec![0.5; SCHEDULE_BUCKETS],
        max_abs: 0.5,
    });
    let (mut walked, _, _) = way_round(flat);
    walked.set_familiar(FamiliarField::from_bytes(vec![0, 0, 254, 254, 254]));
    for (mut router, factor, weight) in [
        (hilly, Factor::Hill, 5.0),
        (sunlit, Factor::Shade, -1.0),
        (walked, Factor::Familiar, 1.0),
    ] {
        let mut weights = gates(false, false, true);
        weights.set(factor, weight);
        let plan = run_to_end(router.plan_routes(&start, &dest, &weights, &mut |_| {}));
        // The lens's way round, then the straight walk only a lowered weight finds.
        let round: Vec<bool> = plan
            .routes
            .iter()
            .map(|route| route.result.steps.iter().any(|step| step.edge == 3))
            .collect();
        assert_eq!(round, [true, false], "{factor:?}");
        assert!(plan.searches > 5, "{factor:?}: {}", plan.searches);
    }
}

#[test]
fn nothing_beats_the_most_scenic_trip_or_the_quickest() {
    let travel_seconds = [900.0, 600.0, 1200.0, 600.0, 900.0];
    let scenic_scores = [30.0, 10.0, 40.0, 10.0, 5.0];
    assert_eq!(undominated(&travel_seconds, &[&scenic_scores]), [0, 1, 2]);
}

/// Every set of up to three beside the first, scored as the search scores them, ties as it breaks them.
fn enumerate_cards(separations: &[Vec<f64>], travel_seconds: &[f64]) -> Vec<usize> {
    fn walk_sets(
        from: usize,
        picked: &mut Vec<usize>,
        best: &mut (Vec<usize>, f64, f64),
        separations: &[Vec<f64>],
        travel_seconds: &[f64],
    ) {
        let members: Vec<usize> = std::iter::once(0).chain(picked.iter().copied()).collect();
        let seconds: f64 = picked.iter().map(|&member| travel_seconds[member]).sum();
        let mut closest = f64::INFINITY;
        for (index, &left) in members.iter().enumerate() {
            for &right in &members[index + 1..] {
                closest = closest.min(separations[left][right]);
            }
        }
        let (best_set, best_separation, best_seconds) = best;
        let better = !picked.is_empty()
            && closest >= DIFFERENT_METERS
            && (picked.len() > best_set.len()
                || (picked.len() == best_set.len()
                    && (closest > *best_separation
                        || (closest == *best_separation && seconds < *best_seconds))));
        if better {
            *best = (picked.clone(), closest, seconds);
        }
        if picked.len() < 3 {
            for next in from..separations.len() {
                picked.push(next);
                walk_sets(next + 1, picked, best, separations, travel_seconds);
                picked.pop();
            }
        }
    }
    let mut best = (Vec::new(), 0.0, 0.0);
    walk_sets(1, &mut Vec::new(), &mut best, separations, travel_seconds);
    std::iter::once(0).chain(best.0).collect()
}

/// Twenty routes scattered over a 300 m square, from the TS's linear congruential generator.
fn random_pool(seed: u32) -> (Vec<Vec<f64>>, Vec<f64>) {
    let mut state = f64::from(seed);
    let mut random = || {
        state = (state * 1_103_515_245.0 + 12345.0) % 2_147_483_648.0;
        state / 2_147_483_648.0
    };
    let points: Vec<(f64, f64)> = (0..20)
        .map(|_| (random() * 300.0, random() * 300.0))
        .collect();
    let separations = points
        .iter()
        .map(|&(left_east, left_north)| {
            points
                .iter()
                .map(|&(right_east, right_north)| {
                    (left_east - right_east).hypot(left_north - right_north)
                })
                .collect()
        })
        .collect();
    let travel_seconds = points.iter().map(|_| 600.0 + random() * 600.0).collect();
    (separations, travel_seconds)
}

#[test]
fn the_search_over_sets_finds_what_enumerating_every_set_finds() {
    for seed in 1..=50 {
        let (separations, travel_seconds) = random_pool(seed);
        assert_eq!(
            select_cards(&separations, &travel_seconds),
            enumerate_cards(&separations, &travel_seconds),
            "seed {seed}"
        );
    }
}

const LANE_ID: u32 = 0x1234_5678;
const RIDE_SECONDS: f64 = 180.0;
const FIRST_DEPARTURE: f64 = 8.0 * 3600.0;
const WEST_SIDEWALK: usize = 0;
const EAST_SIDEWALK: usize = 1;

/// Down into the west station and back up.
fn access_seconds() -> f64 {
    90.0 + (haversine_meters(40.7, -74.0, 40.7 + 900.0 * SCALE, -74.0) / WALK_METERS_PER_SECOND)
        .round()
}

/// One westbound line between a west station and an east curbside stop over a ~900 s walk, with
/// trains every ten minutes from 08:00 and the walker leaving just in time for the first; with
/// `detours`, two greener doglegs so the greenest walk isn't the quickest.
fn transit_router(detours: bool) -> Router {
    let walk_seconds = access_seconds() - 90.0;
    let station = |a, b, kind, seconds: f64, name_id| EdgeSpec {
        kind,
        duration_seconds: seconds as u16,
        name_id,
        ..walk(a, b)
    };
    let stay_aboard = |a, b| EdgeSpec {
        flags: STAY_ABOARD_FLAG,
        ..station(a, b, KIND_RIDE, 0.0, NAME_NONE)
    };
    let main = |a, b, cover| EdgeSpec {
        name_id: 0,
        ..leafy(a, b, cover)
    };
    let mut nodes: Vec<NodeSpec> = [
        (0, 0),
        (7000, 0),
        (14_000, 0),
        (0, 900),
        (14_000, 900),
        (0, 900),
        (14_000, 900),
        (0, 900),
        (14_000, 900),
    ]
    .into_iter()
    .map(|(qx, qy)| NodeSpec {
        qx,
        qy,
        component: 0,
    })
    .collect();
    let mut edges = vec![
        main(0, 1, 0.5),
        main(1, 2, 0.5),
        station(3, 0, KIND_ACCESS, access_seconds(), 1),
        station(4, 2, KIND_ACCESS, 30.0 + walk_seconds, 2),
        station(3, 5, KIND_BOARD, 0.0, 3),
        station(7, 3, KIND_ACCESS, 30.0, NAME_NONE),
        station(5, 8, KIND_RIDE, RIDE_SECONDS, 3),
        station(4, 6, KIND_BOARD, 0.0, 3),
        station(8, 4, KIND_ACCESS, 30.0, NAME_NONE),
        stay_aboard(7, 5),
        stay_aboard(8, 6),
    ];
    if detours {
        for (detour, cover) in [(9, 0.8), (10, 0.95)] {
            nodes.push(NodeSpec {
                qx: 7000,
                qy: -2000 * (detour - 8),
                component: 0,
            });
            edges.push(main(0, detour as u32, cover));
            edges.push(main(detour as u32, 2, cover));
        }
    }
    let graph = measured(GraphSpec {
        nodes,
        edges,
        names: [
            "Main Street",
            "West Street",
            "East Street",
            "Q",
            "Cross-town Local",
            "q",
        ]
        .map(str::to_owned)
        .to_vec(),
        transit_routes: vec![RouteSpec {
            color: [0x00, 0x39, 0xa6],
            text_color: [0xff, 0xff, 0xff],
            short_name: 3,
            long_name: 4,
            id: 5,
        }],
        board: vec![
            BoardSpec {
                edge: 4,
                lane: LANE_ID,
                route: 0,
                stop: 0,
            },
            BoardSpec {
                edge: 7,
                lane: LANE_ID,
                route: 0,
                stop: 1,
            },
        ],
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
        ..GraphSpec::default()
    });
    let mut router = router_over(graph);
    router.fields.transit = Some(TransitTimetable {
        departure_seconds_of_day: FIRST_DEPARTURE - access_seconds(),
        covered: HashSet::from([LANE_ID]),
        lanes: HashMap::from([(
            LANE_ID,
            ResolvedLane {
                offsets: vec![0.0, RIDE_SECONDS],
                bands: vec![Band {
                    start: FIRST_DEPARTURE,
                    end: 10.0 * 3600.0,
                    headway: 600.0,
                }],
            },
        )]),
    });
    router
}

fn transit_ends(router: &Router) -> (Snap, Snap) {
    (
        snap_at(router.graph(), 0, WEST_SIDEWALK),
        snap_at(router.graph(), 2, EAST_SIDEWALK),
    )
}

fn riding_weights(tree: f64, transit: f64) -> Weights {
    Weights {
        tree,
        transit,
        ..gates(true, true, true)
    }
}

fn rides(result: &RouteResult) -> bool {
    result.steps.iter().any(|step| step.kind == EdgeKind::Ride)
}

#[test]
fn the_sweep_baseline_is_the_fastest_walk_not_the_ride() {
    let mut router = transit_router(true);
    let (start, dest) = transit_ends(&router);
    let on_foot = search(&router, &start, &dest, &gates(true, false, true)).expect("a walk");
    let plan = run_to_end(router.plan_routes(
        &start,
        &dest,
        &riding_weights(MAX_TREE_WEIGHT, MAX_TRANSIT_WEIGHT),
        &mut |_| {},
    ));
    let walks: Vec<f64> = plan
        .routes
        .iter()
        .filter(|planned| planned.result.transit_seconds == 0.0)
        .map(|planned| planned.result.travel_seconds)
        .collect();
    assert!(walks.len() >= 2, "{walks:?}");
    let quickest = walks.into_iter().fold(f64::INFINITY, f64::min);
    assert!((quickest - on_foot.travel_seconds).abs() < 1e-6);
}

#[test]
fn the_fastest_trip_is_a_card_even_where_the_lens_charges_a_ride() {
    let mut router = transit_router(true);
    let (start, dest) = transit_ends(&router);
    let fastest = search(&router, &start, &dest, &riding_weights(0.0, 0.0)).expect("a trip");
    let plan = run_to_end(router.plan_routes(
        &start,
        &dest,
        &riding_weights(MAX_TREE_WEIGHT, MAX_TRANSIT_WEIGHT),
        &mut |_| {},
    ));
    let quickest = plan
        .routes
        .iter()
        .map(|planned| planned.result.travel_seconds)
        .fold(f64::INFINITY, f64::min);
    assert!((quickest - fastest.travel_seconds).abs() < 1e-6);
}

#[test]
fn dropping_the_transit_penalty_offers_the_ride() {
    let mut router = transit_router(false);
    let (start, dest) = transit_ends(&router);
    let plan = run_to_end(router.plan_routes(
        &start,
        &dest,
        &riding_weights(0.0, MAX_TRANSIT_WEIGHT),
        &mut |_| {},
    ));
    let riding: Vec<_> = plan
        .routes
        .iter()
        .filter(|planned| rides(&planned.result))
        .collect();
    assert_eq!(riding.len(), 1);
    assert!(riding[0].result.transit_seconds > 0.0);
}

#[test]
fn a_ride_is_offered_the_walk_and_the_surface_route_as_searches_of_their_own() {
    let mut router = transit_router(false);
    let (start, dest) = transit_ends(&router);
    let plan =
        run_to_end(router.plan_routes(&start, &dest, &riding_weights(0.0, 0.0), &mut |_| {}));
    // Here the ride is quicker and the lens prices nothing the walk has, so the walk earns no card.
    assert_eq!(
        plan.routes
            .iter()
            .filter(|planned| rides(&planned.result))
            .count(),
        1
    );
    // The lens's own, then transit barred, then ferries barred too; every back-off is the lens again.
    assert_eq!(plan.searches, 3);
}

/// Weights for the pin tests: trees, and every switch off but sheds.
fn pin_weights() -> Weights {
    Weights {
        tree: 0.8,
        ..gates(false, false, false)
    }
}

fn crossing(a: u32, b: u32) -> EdgeSpec {
    EdgeSpec {
        kind: KIND_CROSSING,
        ..walk(a, b)
    }
}

fn pinned_graph(points: &[(f64, f64)], edges: Vec<EdgeSpec>) -> Graph {
    equatorial(
        points
            .iter()
            .map(|&(east, north)| node_east_north(east, north))
            .collect(),
        edges,
    )
}

fn pin_at(graph: &Graph, node: usize) -> Waypoint {
    Waypoint {
        lat: graph.node_lat(node),
        lng: graph.node_lng(node),
    }
}

/// A step the search would not produce, for routes built by hand.
fn walk_step(graph: &Graph, edge: usize, share: f64) -> RouteStep {
    RouteStep {
        edge,
        forward: share > 0.0,
        kind: graph.kind(edge),
        side: None,
        name: None,
        cover: 0.0,
        length_meters: graph.length(edge) * share.abs(),
    }
}

/// Steps along these edges forward, the first and last walked half way as a real query's are.
fn halfway_ends(graph: &Graph, edges: &[usize]) -> Vec<RouteStep> {
    let last = edges.len() - 1;
    edges
        .iter()
        .enumerate()
        .map(|(index, &edge)| {
            walk_step(
                graph,
                edge,
                if index == 0 || index == last {
                    0.5
                } else {
                    1.0
                },
            )
        })
        .collect()
}

fn mid_edge_snap(graph: &Graph, edge: usize) -> Snap {
    let (node_a, node_b) = (graph.node_a(edge), graph.node_b(edge));
    Snap {
        edge,
        meters_from_a: graph.length(edge) / 2.0,
        point: LatLng {
            lat: (graph.node_lat(node_a) + graph.node_lat(node_b)) / 2.0,
            lng: (graph.node_lng(node_a) + graph.node_lng(node_b)) / 2.0,
        },
        distance_meters: 0.0,
        component: 0,
    }
}

/// A leafy detour 8% longer than a bare edge, over a corner, the only thing that can hold Google to it.
struct Diamond {
    corner: usize,
    direct: usize,
    around: [usize; 2],
}

fn diamond_chain(covers: &[f64]) -> (Router, RouteResult, Vec<Diamond>) {
    let mut points = vec![(-200.0, 0.0), (0.0, 0.0)];
    let mut edges = vec![walk(0, 1)];
    let mut diamonds = Vec::new();
    let mut junction = 1;
    for (index, &cover) in covers.iter().enumerate() {
        let east = index as f64 * 300.0;
        points.push((east + 150.0, 60.0));
        let corner = points.len() as u32 - 1;
        // A curb across the street from the corner.
        points.push((east + 150.0, 120.0));
        let curb = corner + 1;
        points.push((east + 300.0, 0.0));
        let next = curb + 1;
        let direct = edges.len();
        edges.extend([
            walk(junction, next),
            leafy(junction, corner, cover),
            leafy(corner, next, cover),
            crossing(corner, curb),
        ]);
        diamonds.push(Diamond {
            corner: corner as usize,
            direct,
            around: [direct + 1, direct + 2],
        });
        junction = next;
    }
    points.push((covers.len() as f64 * 300.0 + 200.0, 0.0));
    edges.push(walk(junction, points.len() as u32 - 1));
    let lead_out = edges.len() - 1;
    let graph = pinned_graph(&points, edges);
    let router = router_over(graph);
    let route = search(
        &router,
        &mid_edge_snap(router.graph(), 0),
        &mid_edge_snap(router.graph(), lead_out),
        &pin_weights(),
    )
    .expect("the chain connects");
    (router, route, diamonds)
}

fn corners(router: &Router, diamonds: &[Diamond]) -> Vec<Waypoint> {
    diamonds
        .iter()
        .map(|diamond| pin_at(router.graph(), diamond.corner))
        .collect()
}

#[test]
fn proxy_weights_price_an_edge_at_exactly_its_walk() {
    let graph = pinned_graph(
        &[(0.0, 0.0), (100.0, 0.0), (100.0, 20.0)],
        vec![leafy(0, 1, 0.9), crossing(1, 2)],
    );
    let router = router_over(graph);
    let network = router.network();
    for edge in [0, 1] {
        let priced = network.eff_seconds(edge, &PROXY_WEIGHTS, 0.0, router.graph().node_a(edge));
        assert!((priced - router.graph().walk_seconds(edge, true)).abs() < 1e-9);
    }
}

#[test]
fn the_proxy_walks_with_the_rail_barred() {
    let router = transit_router(false);
    let (start, dest) = transit_ends(&router);
    let proxy = search(&router, &start, &dest, &PROXY_WEIGHTS).expect("a walk");
    assert!(!rides(&proxy));
    assert_eq!(PROXY_WEIGHTS.transit, 0.0);
}

#[test]
fn detours_that_fit_the_budget_lose_nothing() {
    let (router, route, diamonds) = diamond_chain(&[0.5, 0.5, 0.5]);
    let plan = plan_waypoints(&router.network(), &route.steps, &pin_weights(), 9);
    assert_eq!(plan.candidate_count, 3);
    assert_eq!(plan.waypoints, corners(&router, &diamonds));
    assert!(plan.lost_seconds.abs() < 1e-6);
}

#[test]
fn with_no_pins_the_loss_is_every_detour_value() {
    let (router, route, diamonds) = diamond_chain(&[0.5, 0.5, 0.5]);
    let weights = pin_weights();
    let network = router.network();
    let priced = |edge| network.eff_seconds(edge, &weights, 0.0, router.graph().node_a(edge));
    let forfeited: f64 = diamonds
        .iter()
        .map(|diamond| priced(diamond.direct) - diamond.around.map(priced).iter().sum::<f64>())
        .sum();
    let plan = plan_waypoints(&network, &route.steps, &weights, 0);
    assert!(plan.waypoints.is_empty());
    assert!((plan.lost_seconds - forfeited).abs() < 1e-6);
}

#[test]
fn a_short_budget_is_spent_on_the_leafiest_detours() {
    let (router, route, diamonds) = diamond_chain(&[0.2, 0.5, 0.9]);
    let network = router.network();
    let one = plan_waypoints(&network, &route.steps, &pin_weights(), 1);
    assert_eq!(one.waypoints, corners(&router, &diamonds[2..]));
    let two = plan_waypoints(&network, &route.steps, &pin_weights(), 2);
    assert_eq!(two.waypoints, corners(&router, &diamonds[1..]));
    assert!(two.lost_seconds < one.lost_seconds);
}

#[test]
fn two_curbs_of_one_crossing_are_one_candidate() {
    // Google snaps both curbs of a crossing to one road node, so a pin lands on the earlier.
    let graph = pinned_graph(
        &[
            (-100.0, 0.0),
            (0.0, 0.0),
            (150.0, 0.0),
            (150.0, 50.0),
            (300.0, 50.0),
            (500.0, 50.0),
        ],
        vec![
            walk(0, 1),
            leafy(1, 2, 0.6),
            crossing(2, 3),
            leafy(3, 4, 0.6),
            walk(4, 5),
            walk(1, 4),
        ],
    );
    let steps = halfway_ends(&graph, &[0, 1, 2, 3, 4]);
    let router = router_over(graph);
    let plan = plan_waypoints(&router.network(), &steps, &pin_weights(), 9);
    assert_eq!(plan.candidate_count, 1);
    assert_eq!(plan.waypoints, [pin_at(router.graph(), 2)]);
}

#[test]
fn a_crossing_chained_through_an_island_is_one_intersection() {
    // 60 m apart, so only the crossing chain through the island says these are one place.
    let graph = pinned_graph(
        &[
            (-100.0, 0.0),
            (0.0, 0.0),
            (150.0, 0.0),
            (150.0, 30.0),
            (150.0, 60.0),
            (300.0, 60.0),
            (500.0, 60.0),
        ],
        vec![
            walk(0, 1),
            leafy(1, 2, 0.6),
            crossing(2, 3),
            crossing(3, 4),
            leafy(4, 5, 0.6),
            walk(5, 6),
            walk(1, 5),
        ],
    );
    let steps = halfway_ends(&graph, &[0, 1, 2, 3, 4, 5]);
    let router = router_over(graph);
    let plan = plan_waypoints(&router.network(), &steps, &pin_weights(), 9);
    assert_eq!(plan.candidate_count, 1);
    assert_eq!(plan.waypoints, [pin_at(router.graph(), 2)]);
}

#[test]
fn a_link_to_a_nearby_path_is_a_second_intersection() {
    // A link is not a way across a street, so a curb and a path mouth 20 m apart are two pins.
    let graph = pinned_graph(
        &[
            (-100.0, 0.0),
            (0.0, 0.0),
            (150.0, 60.0),
            (150.0, 100.0),
            (170.0, 60.0),
            (170.0, 100.0),
            (400.0, 0.0),
            (600.0, 0.0),
        ],
        vec![
            walk(0, 1),
            leafy(1, 2, 0.6),
            crossing(2, 3),
            EdgeSpec {
                kind: KIND_LINK,
                ..walk(2, 4)
            },
            crossing(4, 5),
            leafy(4, 6, 0.6),
            walk(6, 7),
            walk(1, 6),
            walk(2, 6),
        ],
    );
    let steps = halfway_ends(&graph, &[0, 1, 3, 5, 6]);
    let router = router_over(graph);
    let plan = plan_waypoints(&router.network(), &steps, &pin_weights(), 9);
    assert_eq!(plan.candidate_count, 2);
    assert_eq!(
        plan.waypoints,
        [pin_at(router.graph(), 2), pin_at(router.graph(), 4)]
    );
}

#[test]
fn an_equal_cost_way_round_costs_the_route_nothing() {
    // The edge order makes the search settle the bare way first.
    let graph = pinned_graph(
        &[
            (-100.0, 0.0),
            (0.0, 0.0),
            (150.0, 80.0),
            (150.0, -80.0),
            (300.0, 0.0),
            (500.0, 0.0),
            (150.0, 140.0),
        ],
        vec![
            walk(0, 1),
            leafy(1, 2, 0.9),
            leafy(2, 4, 0.9),
            walk(1, 3),
            walk(3, 4),
            walk(4, 5),
            crossing(2, 6),
        ],
    );
    let steps = halfway_ends(&graph, &[0, 1, 2, 5]);
    let router = router_over(graph);
    let plan = plan_waypoints(&router.network(), &steps, &pin_weights(), 0);
    assert!(plan.waypoints.is_empty());
    assert!(plan.lost_seconds.abs() < 1e-6);
}

#[test]
fn a_route_doubling_back_through_a_node_still_plans() {
    let graph = pinned_graph(
        &[
            (-100.0, 0.0),
            (0.0, 0.0),
            (0.0, 120.0),
            (0.0, 180.0),
            (200.0, 0.0),
            (400.0, 0.0),
            (0.0, -60.0),
        ],
        vec![
            walk(0, 1),
            walk(1, 2),
            crossing(2, 3),
            walk(1, 4),
            walk(4, 5),
            crossing(1, 6),
        ],
    );
    let steps = [
        walk_step(&graph, 0, 0.5),
        walk_step(&graph, 1, 1.0),
        walk_step(&graph, 1, -1.0),
        walk_step(&graph, 3, 1.0),
        walk_step(&graph, 4, 0.5),
    ];
    let router = router_over(graph);
    let plan = plan_waypoints(&router.network(), &steps, &gates(false, false, false), 9);
    // The spur's end; the junction's second visit is not a candidate.
    assert_eq!(plan.candidate_count, 1);
    assert!(plan.waypoints.len() <= 1);
}

#[test]
fn the_worker_answer_is_the_planner_pins() {
    let (mut router, route, diamonds) = diamond_chain(&[0.5, 0.5, 0.5]);
    let expected = plan_waypoints(
        &router.network(),
        &route.steps,
        &pin_weights(),
        MAX_WAYPOINTS,
    );
    let answered = router.answer_waypoints(&clock(), &pin_weights(), &route.steps);
    assert_eq!(answered, expected);
    assert_eq!(answered.waypoints, corners(&router, &diamonds));
}

#[test]
fn a_route_that_rides_is_handed_over_with_no_pins() {
    let router = transit_router(false);
    let (start, dest) = transit_ends(&router);
    let route = search(&router, &start, &dest, &riding_weights(0.0, 0.0)).expect("a ride");
    assert!(rides(&route));
    let plan = plan_waypoints(
        &router.network(),
        &route.steps,
        &riding_weights(0.0, 0.0),
        MAX_WAYPOINTS,
    );
    assert!(plan.rides);
    assert!(plan.waypoints.is_empty());
    assert_eq!(plan.lost_seconds, 0.0);
}

fn drag_weights(tree: f64, ferry: f64, allow_ferries: bool) -> Weights {
    Weights {
        tree,
        ferry,
        ..gates(allow_ferries, false, true)
    }
}

/// A 4x4 grid of varied cover, each core node with a stub leaf the snaps sit on, so the solver
/// settles the core node before its leaf and the approximate goal test is exact.
struct Grid {
    router: Router,
    stub_of: Vec<usize>,
}

impl Grid {
    fn new(with_ferry: bool, ascent: u8) -> Self {
        let core = |row: usize, column: usize| {
            node_at(40.7 + row as f64 * 0.01, -74.0 + column as f64 * 0.012)
        };
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        let mut bump = 0;
        for row in 0..4 {
            for column in 0..4 {
                nodes.push(core(row, column));
                let here = (row * 4 + column) as u32;
                if column < 3 {
                    edges.push(leafy(here, here + 1, 0.1 + f64::from(bump % 7) * 0.09));
                    bump += 1;
                }
                if row < 3 {
                    edges.push(leafy(here, here + 4, 0.05 + f64::from(bump % 6) * 0.11));
                    bump += 1;
                }
            }
        }
        if with_ferry {
            edges.push(EdgeSpec {
                kind: KIND_FERRY,
                duration_seconds: 200,
                ..walk(0, 15)
            });
        }
        let mut stub_of = Vec::new();
        for node in 0..16 {
            let (row, column) = (node / 4, node % 4);
            let leaf = nodes.len() as u32;
            nodes.push(node_at(
                40.7 + row as f64 * 0.01 + 0.003,
                -74.0 + column as f64 * 0.012 + 0.003,
            ));
            stub_of.push(edges.len());
            edges.push(leafy(node as u32, leaf, 0.2));
        }
        for edge in &mut edges {
            edge.ascent = ascent;
        }
        Self {
            router: router_over(equatorial(nodes, edges)),
            stub_of,
        }
    }

    fn snap(&self, core: usize) -> Snap {
        snap_at(self.router.graph(), core, self.stub_of[core])
    }

    fn solve(&self, from: usize, to: usize, weights: &Weights) -> RouteResult {
        let network = self.router.network();
        RouteSolver::new(&network, &self.snap(from), weights, 0.0, 1.0)
            .solve_approx(&network, &self.snap(to))
            .expect("the grid connects")
    }
}

/// A 3x3 grid with eight destinations on spurs of their own, so persistent state stays sound
/// across queries.
fn star() -> (Router, Snap, Vec<Snap>) {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut bump = 0;
    for row in 0..3 {
        for column in 0..3 {
            nodes.push(node_at(
                40.7 + f64::from(row) * 0.01,
                -74.0 + f64::from(column) * 0.012,
            ));
            let here = row * 3 + column;
            if column < 2 {
                edges.push(leafy(here, here + 1, 0.1 + f64::from(bump % 5) * 0.12));
                bump += 1;
            }
            if row < 2 {
                edges.push(leafy(here, here + 3, 0.08 + f64::from(bump % 4) * 0.13));
                bump += 1;
            }
        }
    }
    nodes.push(node_at(40.697, -74.003));
    let source_stub = edges.len();
    edges.push(leafy(0, 9, 0.2));
    let mut dest_stubs = Vec::new();
    for anchor in [8_u32, 2, 6, 4, 5, 1, 7, 3] {
        let (row, column) = (f64::from(anchor / 3), f64::from(anchor % 3));
        let junction = nodes.len() as u32;
        for offset in [0.004, 0.007] {
            nodes.push(node_at(
                40.7 + row * 0.01 + offset,
                -74.0 + column * 0.012 + offset,
            ));
        }
        edges.push(leafy(anchor, junction, 0.15));
        dest_stubs.push((edges.len(), junction as usize + 1));
        edges.push(leafy(junction, junction + 1, 0.25));
    }
    let graph = equatorial(nodes, edges);
    let source = snap_at(&graph, 0, source_stub);
    let dests = dest_stubs
        .into_iter()
        .map(|(stub, leaf)| snap_at(&graph, leaf, stub))
        .collect();
    (router_over(graph), source, dests)
}

/// Plain Dijkstra over every node, the drag solver's oracle.
fn oracle_cost(router: &Router, start: &Snap, dest: &Snap, weights: &Weights) -> f64 {
    let network = router.network();
    let graph = router.graph();
    let per_meter = |edge| network.edge_multiplier(edge, weights, 0.0) / WALK_METERS_PER_SECOND;
    let mut distance = vec![f64::INFINITY; graph.node_count()];
    let mut settled = vec![false; graph.node_count()];
    distance[graph.node_a(start.edge)] = start.meters_from_a * per_meter(start.edge);
    distance[graph.node_b(start.edge)] =
        (graph.length(start.edge) - start.meters_from_a) * per_meter(start.edge);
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
    let mut best = (distance[graph.node_a(dest.edge)] + dest.meters_from_a * per_meter(dest.edge))
        .min(
            distance[graph.node_b(dest.edge)]
                + (graph.length(dest.edge) - dest.meters_from_a) * per_meter(dest.edge),
        );
    if start.edge == dest.edge {
        best = best.min((dest.meters_from_a - start.meters_from_a).abs() * per_meter(start.edge));
    }
    best
}

fn effective_cost(router: &Router, result: &RouteResult, weights: &Weights) -> f64 {
    let network = router.network();
    result
        .steps
        .iter()
        .map(|step| {
            if step.kind == EdgeKind::Ferry {
                router.graph().duration_seconds(step.edge) * ferry_crossing_discount(weights)
            } else {
                step.length_meters / WALK_METERS_PER_SECOND
                    * network.edge_multiplier(step.edge, weights, 0.0)
            }
        })
        .sum()
}

fn assert_chained(graph: &Graph, result: &RouteResult) {
    for pair in result.steps.windows(2) {
        let exit = if pair[0].forward {
            graph.node_b(pair[0].edge)
        } else {
            graph.node_a(pair[0].edge)
        };
        let entry = if pair[1].forward {
            graph.node_a(pair[1].edge)
        } else {
            graph.node_b(pair[1].edge)
        };
        assert_eq!(exit, entry);
    }
}

const TREE_WEIGHTS: [f64; 4] = [0.0, 0.3, 0.6, 1.0];

#[test]
fn the_drag_solver_is_optimal_with_ferries_off() {
    // Ferries off keeps the heuristic consistent, so the approximate goal test hits the true optimum.
    let grid = Grid::new(false, 0);
    for (from, to) in [
        (0, 5),
        (0, 10),
        (0, 15),
        (3, 12),
        (1, 14),
        (6, 9),
        (15, 0),
        (11, 4),
    ] {
        for tree in TREE_WEIGHTS {
            let weights = drag_weights(tree, 0.0, false);
            let solved = grid.solve(from, to, &weights);
            assert_chained(grid.router.graph(), &solved);
            let length: f64 = solved.steps.iter().map(|step| step.length_meters).sum();
            assert!((solved.length_meters - length).abs() < 1e-3);
            assert!((solved.walk_meters - length).abs() < 1e-3);
            let optimum = oracle_cost(&grid.router, &grid.snap(from), &grid.snap(to), &weights);
            let cost = effective_cost(&grid.router, &solved, &weights);
            assert!((cost - optimum).abs() < 1e-3, "{from}->{to} tree {tree}");
        }
    }
}

#[test]
fn one_reused_solver_stays_optimal_across_destinations() {
    let (router, source, dests) = star();
    let network = router.network();
    for tree in TREE_WEIGHTS {
        let weights = drag_weights(tree, 0.0, false);
        let mut solver = RouteSolver::new(&network, &source, &weights, 0.0, 1.0);
        for dest in &dests {
            let solved = solver
                .solve_approx(&network, dest)
                .expect("the star connects");
            assert_chained(router.graph(), &solved);
            let optimum = oracle_cost(&router, &source, dest, &weights);
            assert!((effective_cost(&router, &solved, &weights) - optimum).abs() < 1e-3);
        }
    }
}

#[test]
fn a_reused_solver_stays_optimal_through_settled_nodes() {
    // Later destinations route through core nodes an earlier query already settled.
    let grid = Grid::new(false, 0);
    let network = grid.router.network();
    for tree in TREE_WEIGHTS {
        let weights = drag_weights(tree, 0.0, false);
        let mut solver = RouteSolver::new(&network, &grid.snap(0), &weights, 0.0, 1.0);
        for to in [5, 6, 10, 9, 15, 11, 2, 8, 13, 0] {
            let dest = grid.snap(to);
            let solved = solver
                .solve_approx(&network, &dest)
                .expect("the grid connects");
            assert_chained(grid.router.graph(), &solved);
            let optimum = oracle_cost(&grid.router, &grid.snap(0), &dest, &weights);
            let cost = effective_cost(&grid.router, &solved, &weights);
            assert!((cost - optimum).abs() < 1e-3, "tree {tree} to {to}");
        }
    }
}

#[test]
fn reversing_a_route_flips_it_and_keeps_its_totals() {
    let grid = Grid::new(false, 0);
    let forward = grid.solve(0, 14, &drag_weights(0.6, 0.0, false));
    let reversed = reverse_result(&grid.router.network(), &forward);
    assert_eq!(reversed.length_meters, forward.length_meters);
    assert_eq!(reversed.walk_meters, forward.walk_meters);
    assert_eq!(reversed.factors, forward.factors);
    // This grid is flat, so the re-run ETA matches.
    assert!((reversed.travel_seconds - forward.travel_seconds).abs() < 1e-9);
    assert_eq!(reversed.start, forward.dest);
    assert_eq!(reversed.dest, forward.start);
    let mut lats = forward.lats.clone();
    lats.reverse();
    let mut lngs = forward.lngs.clone();
    lngs.reverse();
    assert_eq!(reversed.lats, lats);
    assert_eq!(reversed.lngs, lngs);
    assert_eq!(reversed.steps.len(), forward.steps.len());
    for (mirror, step) in reversed.steps.iter().rev().zip(&forward.steps) {
        assert_eq!(mirror.edge, step.edge);
        assert_eq!(mirror.forward, !step.forward);
        assert_eq!(mirror.side, step.side);
    }
}

#[test]
fn reversing_a_route_re_times_the_climb() {
    // In this grid's numbering a 0 -> 15 route walks every edge a to b, so every edge climbs.
    let hilly = Grid::new(false, ((0.08 / 0.35) * 254.0_f64).round() as u8);
    let network = hilly.router.network();
    let climb = search(
        &hilly.router,
        &hilly.snap(0),
        &hilly.snap(15),
        &drag_weights(0.0, 0.0, false),
    )
    .expect("the grid connects");
    let descent = reverse_result(&network, &climb);
    assert!(descent.travel_seconds < climb.travel_seconds);
    let back = reverse_result(&network, &descent);
    assert!((back.travel_seconds - climb.travel_seconds).abs() < 1e-9);
}

#[test]
fn with_ferries_on_the_drag_solver_is_near_optimal() {
    // The ferry credit makes the heuristic inconsistent, so the solver may land slightly above optimal.
    let grid = Grid::new(true, 0);
    let weights = drag_weights(0.6, 0.8, true);
    let mut boarded = 0;
    for (from, to) in [(0, 15), (0, 12), (3, 15), (0, 9)] {
        let solved = grid.solve(from, to, &weights);
        assert_chained(grid.router.graph(), &solved);
        let optimum = oracle_cost(&grid.router, &grid.snap(from), &grid.snap(to), &weights);
        let cost = effective_cost(&grid.router, &solved, &weights);
        assert!(
            cost >= optimum - 1e-6 && cost <= optimum * 1.05,
            "{from}->{to}"
        );
        if solved.steps.iter().any(|step| step.kind == EdgeKind::Ferry) {
            boarded += 1;
        }
    }
    assert!(boarded > 0);
}

#[test]
fn a_start_drag_counts_the_sun_back_from_arrival() {
    // The sun flips the branches between buckets 1 and 2, but the fork is well past that, so a
    // start drag must count the sun back from the arrival.
    let graph = equatorial(
        vec![
            node_at(0.0, 0.0),
            node_at(0.0, 0.015),
            node_at(0.001, 0.018),
            node_at(-0.001, 0.018),
            node_at(0.0, 0.021),
            node_at(0.0, 0.0215),
        ],
        vec![
            walk(0, 1),
            walk(1, 2),
            walk(2, 4),
            walk(1, 3),
            walk(3, 4),
            walk(4, 5),
        ],
    );
    let (start, dest) = (snap_at(&graph, 0, 0), snap_at(&graph, 4, 5));
    let mut router = router_over(graph);
    let upper_sunlit = vec![0, 64, 64, -64, -64, 0];
    let lower_sunlit = upper_sunlit.iter().map(|attr: &i8| -attr).collect();
    router.fields.shade = Some(ShadeField {
        rows: vec![upper_sunlit, lower_sunlit],
        bin_a: (0..SCHEDULE_BUCKETS)
            .map(|bucket| Some(usize::from(bucket >= 2)))
            .collect(),
        bin_b: vec![0; SCHEDULE_BUCKETS],
        weight_a: vec![1.0 / 128.0; SCHEDULE_BUCKETS],
        weight_b: vec![0.0; SCHEDULE_BUCKETS],
        blended: vec![0.5; SCHEDULE_BUCKETS],
        max_abs: 0.5,
    });
    let prefer_sun = Weights {
        shade: 1.0,
        ..gates(false, false, true)
    };
    let branch = |result: Option<RouteResult>| {
        let edges: HashSet<usize> = result
            .expect("the fork connects")
            .steps
            .iter()
            .map(|step| step.edge)
            .collect();
        match (edges.contains(&1), edges.contains(&3)) {
            (true, false) => "upper",
            (false, true) => "lower",
            _ => "both or neither",
        }
    };
    let truth = search(&router, &start, &dest, &prefer_sun);
    let arrival = truth.as_ref().expect("the fork connects").travel_seconds;
    assert_eq!(branch(truth), "lower");
    let network = router.network();
    let backward = RouteSolver::new(&network, &dest, &prefer_sun, arrival, -1.0)
        .solve_approx(&network, &start);
    assert_eq!(branch(backward), "lower");
    // Without the anchor the branches are priced before the flip and the upper one wrongly wins.
    let naive =
        RouteSolver::new(&network, &dest, &prefer_sun, 0.0, 1.0).solve_approx(&network, &start);
    assert_eq!(branch(naive), "upper");
}

fn sidewalk_weights(tree: f64, allow_ferries: bool) -> Weights {
    Weights {
        tree,
        ..gates(allow_ferries, true, true)
    }
}

/// A bare street and a leafy detour that swap over as the tree weight sweeps 0 to 1.
fn fork() -> (Router, Snap, Snap) {
    let graph = equatorial(
        vec![
            node_at(40.75, -73.99),
            node_at(40.75, -73.98),
            node_at(40.76, -73.985),
            node_at(40.75, -73.97),
        ],
        vec![
            leafy(0, 1, 0.05),
            leafy(1, 3, 0.05),
            leafy(0, 2, 0.95),
            leafy(2, 3, 0.95),
        ],
    );
    let (start, dest) = (snap_at(&graph, 0, 0), snap_at(&graph, 3, 1));
    (router_over(graph), start, dest)
}

const SWEEP: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

#[test]
fn the_router_search_is_a_fresh_search() {
    let (mut router, start, dest) = fork();
    for tree in SWEEP {
        let weights = sidewalk_weights(tree, false);
        let expected = search(&router, &start, &dest, &weights);
        assert_eq!(router.search(&start, &dest, &weights), expected);
    }
}

#[test]
fn the_cached_route_is_a_fresh_search_and_says_when_the_path_moved() {
    let (mut router, start, dest) = fork();
    let mut seen = Vec::new();
    for tree in SWEEP {
        let weights = sidewalk_weights(tree, false);
        let expected = search(&router, &start, &dest, &weights);
        let cached = router.route(&start, &dest, &weights);
        assert_eq!(cached.result, expected);
        if cached.changed {
            seen.push(signature(cached.result.as_ref()));
        }
    }
    // Neither path is reported twice in a row, which stops the panel redrawing on a nudge.
    assert!(seen.len() > 1);
    assert!(seen.windows(2).all(|pair| pair[0] != pair[1]));
    assert_eq!(seen.iter().collect::<HashSet<_>>().len(), seen.len());
}

#[test]
fn a_drag_frame_answers_the_moved_end() {
    let (mut router, start, _) = fork();
    let moved = snap_at(router.graph(), 2, 2);
    let weights = sidewalk_weights(0.0, false);
    router.drag_start(DragEnd::Dest);
    let dragged = router.drag_move(&start, &moved, &weights, 0.0);
    assert_eq!(
        signature(dragged.as_ref()),
        signature(search(&router, &start, &moved, &weights).as_ref())
    );
}

#[test]
fn a_start_drag_over_a_boat_that_never_sails_that_way_is_no_route() {
    // The backward solve boards from the far pier; flipped, the trip needs a boat from the near one.
    for sails_from in [2, 1] {
        let graph = equatorial(
            vec![
                node_at(40.7, -74.02),
                node_at(40.7, -74.01),
                node_at(40.65, -74.07),
                node_at(40.65, -74.08),
            ],
            vec![
                walk(0, 1),
                EdgeSpec {
                    kind: KIND_FERRY,
                    duration_seconds: 1500,
                    ..walk(1, 2)
                },
                walk(2, 3),
            ],
        );
        let (anchor, moving) = (snap_at(&graph, 3, 2), snap_at(&graph, 0, 0));
        let mut router = router_over(graph);
        let sailings = || Sailings {
            departures: (0..1440).map(|minute| f64::from(minute) * 60.0).collect(),
            crossings: vec![1500.0; 1440],
            routes: vec![None; 1440],
        };
        router.fields.ferries = Some(FerryTimetable {
            departure_seconds_of_day: 0.0,
            covered: HashSet::from([1]),
            sailings: HashMap::from([(
                1,
                EdgeSailings {
                    node_a: 1,
                    node_b: 2,
                    forward: (sails_from == 1).then(sailings),
                    backward: (sails_from == 2).then(sailings),
                },
            )]),
            min_ride: HashMap::from([(1, 1500.0)]),
        });
        router.drag_start(DragEnd::Start);
        let dragged = router.drag_move(&anchor, &moving, &sidewalk_weights(0.0, true), 3600.0);
        assert!(dragged.is_none(), "sailing from {sails_from}");
    }
}

#[test]
fn a_stepwise_plan_pauses_after_every_search_and_plans_as_a_whole_one() {
    let (mut router, start, dest) = fork();
    let weights = sidewalk_weights(1.0, false);
    let whole = router.plan(&start, &dest, &clock(), &weights, None);
    let (mut stepped, _, _) = fork();
    let departure = clock();
    let mut preview = |_: &RouteResult| {};
    let mut future =
        pin!(stepped.plan_stepwise(&start, &dest, &departure, &weights, None, &mut preview));
    let mut context = Context::from_waker(Waker::noop());
    let mut pauses = 0;
    let reply = loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(reply) => break reply,
            Poll::Pending => pauses += 1,
        }
    };
    assert_eq!(pauses, reply.plan.searches);
    assert_eq!(reply.plan, whole.plan);
}

#[test]
fn a_plan_previews_its_lens_route_then_closes_with_the_planned_set() {
    let (mut router, start, dest) = fork();
    let weights = sidewalk_weights(1.0, false);
    let mut previews = Vec::new();
    let reply = router.plan_previewed(&start, &dest, &clock(), &weights, None, &mut |route| {
        previews.push(route.clone());
    });
    assert_eq!(previews.len(), 1);
    assert_eq!(
        signature(previews.first()),
        signature(search(&router, &start, &dest, &weights).as_ref())
    );
    let (mut fresh, _, _) = fork();
    assert_eq!(
        reply.plan,
        run_to_end(fresh.plan_routes(&start, &dest, &weights, &mut |_| {}))
    );
}

#[test]
fn wind_rows_built_on_an_older_pollen_field_stay_off_a_new_one() {
    let depart_ms = clock().epoch_ms as f64;
    for (built_on, kept) in [(4, false), (5, true)] {
        let (mut router, _, _) = fork();
        router.fields.pollen = Some(PollenField::composite(&[], &[0.0; SLOTS], 4));
        router.pollen_generation = 5;
        router.wind_keep = Some(WindKeep {
            key: WindKey {
                start: (0, 0.0),
                dest: (0, 0.0),
                weights: Weights::default(),
                depart_hour: 0.0,
                winds: Vec::new(),
            },
            field: built_on,
            near: vec![0; 4],
            grown: false,
            wind: PollenWind {
                rows: Vec::new(),
                hour_row: Vec::new(),
                depart_ms: depart_ms + 60_000.0,
            },
            ends: [0, 0],
        });
        router.wind_for(depart_ms, &[0]);
        assert_eq!(router.wind_keep.is_some(), kept);
        let field = router.fields.pollen.as_ref().expect("the field stays");
        assert_eq!(field.wind().is_some(), kept);
    }
}
