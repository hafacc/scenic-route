//! The cost model's rules: crossings, hills, the scenic discounts and penalties, tunnels, walk
//! familiarity, pollen, sun and shade, scaffolding, and the network-distance estimate.

use std::collections::HashMap;
use std::f64::consts::FRAC_PI_2;

use crate::calendar::LocalClock;
use crate::cost::{
    CROSSING_AVOID_MULTIPLE, CROSSING_SECONDS, Network, RouteFields, SHED_AVOID_PENALTY,
    TUNNEL_SHELTER, Weights, hill_fraction_of,
};
use crate::familiar::{
    FAMILIAR_REACH, FamiliarField, WALK_HALF_LIFE_MS, WalkRecord, familiar_byte, familiarity,
};
use crate::graph::{Graph, TUNNEL_FLAG};
use crate::phenology::rain_tau;
use crate::pollen::{DISPLAY_FULL, PollenField, SLOTS, decode_pollen_row, dequantize, full_scale};
use crate::search::{RouteResult, SearchLabels, find_route, network_meters_to};
use crate::shade::{SCHEDULE_BUCKETS, ShadeField};
use crate::sheds::{DEFAULT_DECK_DEPTH_METERS, ShedField};
use crate::snap::{LatLng, Snap, haversine_meters};
use crate::test_graph::{EdgeSpec, GraphSpec, KIND_CROSSING, KIND_RIDE, NodeSpec, build};
use crate::walk::{WALK_METERS_PER_SECOND, edge_grade, grade_speed_factor};

const SCALE: f64 = 1e-6;
// The web's slider ranges, which the core doesn't carry.
const MAX_HIGHWAY_WEIGHT: f64 = 3.0;
const DEFAULT_HIGHWAY_WEIGHT: f64 = 0.45;
const MAX_POLLEN_WEIGHT: f64 = 5.0;
// How far a diamond's halves bow out: evenly, far (a ~35% detour) or barely.
const EVEN: f64 = 0.001;
const FAR: f64 = 0.0028;
const NEAR: f64 = 0.0002;

fn no_pref() -> Weights {
    Weights {
        allow_sheds: true,
        allow_crossings: true,
        ..Weights::default()
    }
}

fn byte(fraction: f64) -> u8 {
    (fraction * 255.0).round().min(254.0) as u8
}

fn bare() -> EdgeSpec {
    EdgeSpec::default()
}

fn joined(a: u32, b: u32, attrs: &EdgeSpec) -> EdgeSpec {
    EdgeSpec {
        a,
        b,
        ..attrs.clone()
    }
}

/// Nodes at (lat, lng) from a (0, 0) origin; an edge left at 0 m gets its straight-line length.
fn located_spec(nodes: &[(f64, f64)], edges: Vec<EdgeSpec>) -> GraphSpec {
    let nodes: Vec<NodeSpec> = nodes
        .iter()
        .map(|&(lat, lng)| NodeSpec {
            qx: (lng / SCALE).round() as i32,
            qy: (lat / SCALE).round() as i32,
            component: 0,
        })
        .collect();
    let edges = edges
        .into_iter()
        .map(|edge| {
            if edge.length > 0.0 {
                return edge;
            }
            let (from, to) = (nodes[edge.a as usize], nodes[edge.b as usize]);
            let length = haversine_meters(
                f64::from(from.qy) * SCALE,
                f64::from(from.qx) * SCALE,
                f64::from(to.qy) * SCALE,
                f64::from(to.qx) * SCALE,
            ) as f32;
            EdgeSpec { length, ..edge }
        })
        .collect();
    GraphSpec {
        origin_lng: 0.0,
        origin_lat: 0.0,
        scale: SCALE,
        nodes,
        edges,
        ..GraphSpec::default()
    }
}

fn located(nodes: &[(f64, f64)], edges: Vec<EdgeSpec>) -> Graph {
    build(&located_spec(nodes, edges))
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

/// Origin 0 to destination 3 by an upper way (edges 1, 2) or a lower one (3, 4), with stubs 0 and 5.
fn diamond(
    upper: &EdgeSpec,
    lower: &EdgeSpec,
    upper_lat: f64,
    lower_lat: f64,
) -> (Graph, Snap, Snap) {
    let graph = located(
        &[
            (0.0, 0.0),
            (upper_lat, 0.0015),
            (-lower_lat, 0.0015),
            (0.0, 0.003),
            (0.0, -0.0005),
            (0.0, 0.0035),
        ],
        vec![
            joined(4, 0, &bare()),
            joined(0, 1, upper),
            joined(1, 3, upper),
            joined(0, 2, lower),
            joined(2, 3, lower),
            joined(3, 5, &bare()),
        ],
    );
    let start = snap_at(&graph, 0, 0);
    let dest = snap_at(&graph, 3, 5);
    (graph, start, dest)
}

fn route(
    graph: &Graph,
    fields: &RouteFields,
    start: &Snap,
    dest: &Snap,
    weights: &Weights,
) -> Option<RouteResult> {
    let mut labels = SearchLabels::new(graph.node_count());
    find_route(
        &Network { graph, fields },
        start,
        dest,
        weights,
        &mut labels,
        None,
    )
}

fn takes(result: &Option<RouteResult>, edges: &[usize]) -> bool {
    result
        .iter()
        .flat_map(|result| &result.steps)
        .any(|step| edges.contains(&step.edge))
}

fn upper_taken(result: &Option<RouteResult>) -> bool {
    takes(result, &[1, 2])
}

fn multiplier(graph: &Graph, fields: &RouteFields, edge: usize, weights: &Weights) -> f64 {
    Network { graph, fields }.edge_multiplier(edge, weights, 0.0)
}

fn min_multiplier(graph: &Graph, fields: &RouteFields, weights: &Weights) -> f64 {
    Network { graph, fields }.min_multiplier(weights)
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() < tolerance,
        "{actual} is not within {tolerance} of {expected}"
    );
}

/// An independent Dijkstra over the same partial-edge ends the search uses.
fn dijkstra_cost(
    graph: &Graph,
    fields: &RouteFields,
    start: &Snap,
    dest: &Snap,
    weights: &Weights,
) -> f64 {
    let network = Network { graph, fields };
    let per_meter =
        |edge: usize| network.edge_multiplier(edge, weights, 0.0) / WALK_METERS_PER_SECOND;
    let node_count = graph.node_count();
    let mut distance = vec![f64::INFINITY; node_count];
    let mut settled = vec![false; node_count];
    distance[graph.node_a(start.edge)] = start.meters_from_a * per_meter(start.edge);
    distance[graph.node_b(start.edge)] =
        (graph.length(start.edge) - start.meters_from_a) * per_meter(start.edge);
    let same_edge = if start.edge == dest.edge {
        (dest.meters_from_a - start.meters_from_a).abs() * per_meter(start.edge)
    } else {
        f64::INFINITY
    };
    while let Some(node) = (0..node_count)
        .filter(|&candidate| !settled[candidate] && distance[candidate].is_finite())
        .min_by(|&left, &right| distance[left].total_cmp(&distance[right]))
    {
        settled[node] = true;
        for edge in graph.neighbors(node) {
            let neighbor = graph.other_end(edge, node);
            let relaxed = distance[node] + network.eff_seconds(edge, weights, 0.0, node);
            distance[neighbor] = distance[neighbor].min(relaxed);
        }
    }
    let dest_per_meter = per_meter(dest.edge);
    same_edge
        .min(distance[graph.node_a(dest.edge)] + dest.meters_from_a * dest_per_meter)
        .min(
            distance[graph.node_b(dest.edge)]
                + (graph.length(dest.edge) - dest.meters_from_a) * dest_per_meter,
        )
}

fn effective_cost(
    graph: &Graph,
    fields: &RouteFields,
    result: &RouteResult,
    weights: &Weights,
) -> f64 {
    result
        .steps
        .iter()
        .map(|step| {
            (step.length_meters / WALK_METERS_PER_SECOND)
                * multiplier(graph, fields, step.edge, weights)
        })
        .sum()
}

fn crossing_graph(nodes: usize, edges: &[(u32, u32, bool, f32)]) -> Graph {
    build(&GraphSpec {
        nodes: (0..nodes)
            .map(|node| NodeSpec {
                qx: 100 * node as i32,
                ..NodeSpec::default()
            })
            .collect(),
        edges: edges
            .iter()
            .map(|&(a, b, crossing, meters)| EdgeSpec {
                kind: if crossing { KIND_CROSSING } else { 0 },
                ..EdgeSpec::walk(a, b, meters)
            })
            .collect(),
        ..GraphSpec::default()
    })
}

/// Curb 0 to curb 1 across one roadway, pavement off each curb.
fn plain_crossing() -> Graph {
    crossing_graph(
        4,
        &[(2, 0, false, 30.0), (0, 1, true, 12.0), (1, 3, false, 30.0)],
    )
}

/// Curb 0, islands 4 and 5, curb 1: one crossing drawn as three chained ways.
fn divided_crossing() -> Graph {
    crossing_graph(
        6,
        &[
            (2, 0, false, 30.0),
            (0, 4, true, 10.0),
            (4, 5, true, 4.0),
            (5, 1, true, 10.0),
            (1, 3, false, 30.0),
        ],
    )
}

const DIVIDED_LEGS: [(usize, usize); 3] = [(1, 0), (2, 4), (3, 5)];

/// What the router adds to an edge on top of its walk, at no scenic weight.
fn crossing_price(graph: &Graph, edge: usize, from_node: usize, allow_crossings: bool) -> f64 {
    let fields = RouteFields::default();
    let network = Network {
        graph,
        fields: &fields,
    };
    let weights = Weights {
        allow_crossings,
        ..no_pref()
    };
    network.eff_seconds(edge, &weights, 0.0, from_node)
        - graph.walk_seconds(edge, from_node == graph.node_a(edge))
}

#[test]
fn stepping_off_the_curb_waits_and_the_pavement_does_not() {
    let graph = plain_crossing();
    let fields = RouteFields::default();
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    assert_eq!(network.crossing_wait(1, 0), CROSSING_SECONDS);
    assert_eq!(network.crossing_wait(1, 1), CROSSING_SECONDS);
    assert_eq!(network.crossing_wait(0, 2), 0.0);
}

#[test]
fn a_median_crossing_waits_once() {
    let graph = divided_crossing();
    assert!(!graph.node_mid_roadway(0) && graph.node_mid_roadway(4));
    let fields = RouteFields::default();
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    let total: f64 = DIVIDED_LEGS
        .iter()
        .map(|&(edge, from)| network.crossing_wait(edge, from))
        .sum();
    assert_eq!(total, CROSSING_SECONDS);
}

#[test]
fn the_wait_rides_on_the_eta_on_top_of_the_walk() {
    let fields = RouteFields::default();
    let plain = plain_crossing();
    let network = Network {
        graph: &plain,
        fields: &fields,
    };
    close(
        network.raw_seconds(1, 0, 0.0),
        12.0 / WALK_METERS_PER_SECOND + CROSSING_SECONDS,
        1e-6,
    );
    let divided = divided_crossing();
    let network = Network {
        graph: &divided,
        fields: &fields,
    };
    close(
        network.raw_seconds(2, 4, 0.0),
        4.0 / WALK_METERS_PER_SECOND,
        1e-6,
    );
}

#[test]
fn allowed_crossings_cost_the_router_nothing_extra() {
    assert_eq!(crossing_price(&plain_crossing(), 1, 0, true), 0.0);
    assert_eq!(crossing_price(&divided_crossing(), 1, 0, true), 0.0);
}

#[test]
fn avoiding_crossings_prices_the_act_not_the_pavement() {
    let graph = plain_crossing();
    close(
        crossing_price(&graph, 1, 0, false),
        CROSSING_SECONDS * CROSSING_AVOID_MULTIPLE,
        1e-9,
    );
    close(crossing_price(&graph, 0, 2, false), 0.0, 1e-9);
}

#[test]
fn a_divided_street_is_priced_once() {
    let graph = divided_crossing();
    let total: f64 = DIVIDED_LEGS
        .iter()
        .map(|&(edge, from)| crossing_price(&graph, edge, from, false))
        .sum();
    close(total, CROSSING_SECONDS * CROSSING_AVOID_MULTIPLE, 1e-9);
}

#[test]
fn crossing_and_crossing_back_is_priced_twice() {
    let graph = plain_crossing();
    close(
        crossing_price(&graph, 1, 0, false) + crossing_price(&graph, 1, 1, false),
        2.0 * CROSSING_SECONDS * CROSSING_AVOID_MULTIPLE,
        1e-9,
    );
}

const BLOCK_METERS: f32 = 100.0;
const REFERENCE_GRADE: f64 = 0.12;
// Same 24 m rise over the same 400 m.
const CONCENTRATED: [f64; 4] = [0.0, 0.0, 0.0, 0.24];
const GRADUAL: [f64; 4] = [0.06; 4];

fn relief_byte(grade: f64) -> u8 {
    ((grade / 0.35).min(1.0) * 254.0).round() as u8
}

/// Edge `i` runs from node `i` to node `i + 1`, climbing then dropping its two grades.
fn chain(slopes: &[(f64, f64)], meters: f32) -> Graph {
    build(&GraphSpec {
        nodes: (0..=slopes.len())
            .map(|node| NodeSpec {
                qx: 1000 * node as i32,
                ..NodeSpec::default()
            })
            .collect(),
        edges: slopes
            .iter()
            .enumerate()
            .map(|(edge, &(ascent, descent))| EdgeSpec {
                ascent: relief_byte(ascent),
                descent: relief_byte(descent),
                ..EdgeSpec::walk(edge as u32, edge as u32 + 1, meters)
            })
            .collect(),
        ..GraphSpec::default()
    })
}

fn stretch(grades: &[f64]) -> Graph {
    chain(
        &grades.iter().map(|&grade| (grade, 0.0)).collect::<Vec<_>>(),
        BLOCK_METERS,
    )
}

fn hill(weight: f64) -> Weights {
    Weights {
        hill: weight,
        ..no_pref()
    }
}

fn hill_penalty(grades: &[f64], weight: f64) -> f64 {
    let graph = stretch(grades);
    let fields = RouteFields::default();
    (0..grades.len())
        .map(|edge| f64::from(BLOCK_METERS) * multiplier(&graph, &fields, edge, &hill(weight)))
        .sum()
}

fn raw_forward(graph: &Graph, edge: usize) -> f64 {
    let fields = RouteFields::default();
    Network {
        graph,
        fields: &fields,
    }
    .raw_seconds(edge, graph.node_a(edge), 0.0)
}

#[test]
fn a_climb_costs_more_concentrated_than_spread_and_grows_with_the_weight() {
    let at_one = hill_penalty(&CONCENTRATED, 1.0) - hill_penalty(&GRADUAL, 1.0);
    let at_four = hill_penalty(&CONCENTRATED, 4.0) - hill_penalty(&GRADUAL, 4.0);
    assert!(at_one > 0.0);
    assert!(at_four > 3.0 * at_one);
}

#[test]
fn at_zero_hill_weight_the_steep_route_still_walks_slower() {
    let seconds = |graph: &Graph| (0..4).map(|edge| raw_forward(graph, edge)).sum::<f64>();
    assert!(seconds(&stretch(&CONCENTRATED)) > seconds(&stretch(&GRADUAL)));
}

#[test]
fn the_hill_penalty_is_the_weight_at_the_reference_grade_and_grows_quadratically() {
    let graph = stretch(&[REFERENCE_GRADE, 2.0 * REFERENCE_GRADE]);
    let fields = RouteFields::default();
    // To one decimal: 12% round-trips through a byte as 11.94%.
    close(multiplier(&graph, &fields, 0, &hill(1.0)), 2.0, 0.05);
    close(multiplier(&graph, &fields, 1, &hill(1.0)), 5.0, 0.05);
}

#[test]
fn a_steep_street_is_told_apart_from_the_reference_grade() {
    let graph = stretch(&[0.12, 0.3]);
    close(edge_grade(&graph, 0), 0.12, 0.005);
    close(edge_grade(&graph, 1), 0.3, 0.005);
    close(hill_fraction_of(&graph, 0), 1.0, 0.005);
}

#[test]
fn the_hill_penalty_reads_a_climb_and_a_drop_alike() {
    let graph = chain(&[(0.2, 0.0)], BLOCK_METERS);
    let fields = RouteFields::default();
    close(edge_grade(&graph, 0), 0.2, 0.005);
    close(
        multiplier(&graph, &fields, 0, &hill(1.0)),
        1.0 + (0.2 / REFERENCE_GRADE).powi(2),
        0.05,
    );
}

#[test]
fn a_descent_walks_faster_than_the_climb_back_and_than_the_flat() {
    let graph = chain(&[(0.08, 0.0)], BLOCK_METERS);
    let fields = RouteFields::default();
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    let up = network.raw_seconds(0, 0, 0.0);
    let down = network.raw_seconds(0, 1, 0.0);
    assert!(down < up);
    assert!(down < f64::from(BLOCK_METERS) / WALK_METERS_PER_SECOND);
}

#[test]
fn tobler_peaks_at_a_gentle_descent() {
    assert_eq!(grade_speed_factor(0.0), 1.0);
    close(grade_speed_factor(-0.05), 1.1912, 5e-5);
    close(grade_speed_factor(-0.1), 1.0, 1e-6);
    assert!(grade_speed_factor(-0.3) < 1.0);
    for grade in [0.02, 0.12, 0.3, 0.5] {
        assert!(grade_speed_factor(grade) < 1.0 && grade_speed_factor(grade) > 0.0);
    }
}

#[test]
fn a_cresting_edge_walks_faster_than_a_steady_climb_and_alike_both_ways() {
    let steady = chain(&[(0.2, 0.0)], 200.0);
    let crest = chain(&[(0.1, 0.1)], 200.0);
    close(edge_grade(&steady, 0), edge_grade(&crest, 0), 0.005);
    assert!(raw_forward(&crest, 0) < raw_forward(&steady, 0));
    let fields = RouteFields::default();
    let network = Network {
        graph: &crest,
        fields: &fields,
    };
    close(
        network.raw_seconds(0, 0, 0.0),
        network.raw_seconds(0, 1, 0.0),
        1e-6,
    );
}

#[test]
fn the_per_meter_floor_never_exceeds_a_meter_on_any_slope() {
    let grades = [0.0, 0.01, 0.03, 0.05, 0.1, 0.2, 0.35];
    let slopes: Vec<(f64, f64)> = grades
        .iter()
        .flat_map(|&ascent| grades.iter().map(move |&descent| (ascent, descent)))
        .collect();
    let graph = chain(&slopes, BLOCK_METERS);
    let fields = RouteFields::default();
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    for weight in [0.0, 1.0, 5.0] {
        let floor = network.walk_seconds_coeff(&hill(weight)) * f64::from(BLOCK_METERS);
        for edge in 0..slopes.len() {
            for from_node in [edge, edge + 1] {
                assert!(floor <= network.eff_seconds(edge, &hill(weight), 0.0, from_node));
            }
        }
    }
    // Tobler's 1.1912 peak at a 5% drop, which round-trips through a byte as 4.97%.
    close(graph.max_speed_factor(), 1.1888, 5e-5);
    let gentle_drop = slopes
        .iter()
        .position(|&slope| slope == (0.0, 0.05))
        .unwrap_or_default();
    close(
        f64::from(BLOCK_METERS) / graph.walk_seconds(gentle_drop, true),
        WALK_METERS_PER_SECOND * 1.1888,
        5e-4,
    );
}

#[test]
fn a_flat_graph_keeps_the_flat_bound_exactly() {
    let graph = stretch(&[0.0, 0.0, 0.0]);
    let fields = RouteFields::default();
    assert_eq!(graph.max_speed_factor(), 1.0);
    close(
        Network {
            graph: &graph,
            fields: &fields,
        }
        .walk_seconds_coeff(&no_pref()),
        1.0 / WALK_METERS_PER_SECOND,
        1e-12,
    );
}

fn share(byte: u8) -> f64 {
    f64::from(byte) / 255.0
}

#[test]
fn with_only_tree_weighted_the_multiplier_is_the_tree_discount() {
    let upper = EdgeSpec {
        cover: byte(0.6),
        landmark: byte(0.4),
        ..bare()
    };
    let lower = EdgeSpec {
        highway: byte(0.5),
        ..bare()
    };
    let (graph, _, _) = diamond(&upper, &lower, EVEN, EVEN);
    let fields = RouteFields::default();
    let tree = Weights {
        tree: 0.8,
        ..no_pref()
    };
    for edge in 0..graph.edge_count() {
        close(multiplier(&graph, &fields, edge, &no_pref()), 1.0, 1e-12);
        close(
            multiplier(&graph, &fields, edge, &tree),
            1.0 - 0.8 * share(graph.cover(edge)),
            1e-12,
        );
    }
    close(min_multiplier(&graph, &fields, &no_pref()), 1.0, 1e-12);
    close(
        min_multiplier(&graph, &fields, &tree),
        1.0 - 0.8 * graph.max_cover(),
        1e-12,
    );
}

#[test]
fn discounts_and_penalties_multiply_and_only_discounts_lower_the_floor() {
    let upper = EdgeSpec {
        cover: byte(0.5),
        landmark: byte(0.4),
        art: byte(0.2),
        highway: byte(0.6),
        historic: byte(0.9),
        industrial: byte(0.4),
        bridge: byte(0.8),
        ..bare()
    };
    let (graph, _, _) = diamond(&upper, &bare(), EVEN, EVEN);
    let fields = RouteFields::default();
    let weights = Weights {
        tree: 0.8,
        landmark: 0.5,
        art: 0.3,
        highway: 0.7,
        historic: 0.3,
        industrial: 0.5,
        bridge: 0.3,
        ..no_pref()
    };
    let edge = 1;
    let expected = (1.0 - 0.8 * share(graph.cover(edge)))
        * (1.0 - 0.5 * share(graph.landmark(edge)))
        * (1.0 - 0.3 * share(graph.art(edge)))
        * (1.0 + 0.7 * share(graph.highway(edge)))
        * (1.0 + 0.5 * share(graph.industrial(edge)))
        * (1.0 - 0.3 * share(graph.historic(edge)))
        * (1.0 - 0.3 * share(graph.bridge(edge)));
    close(multiplier(&graph, &fields, edge, &weights), expected, 1e-12);
    let discounts = (1.0 - 0.8 * graph.max_cover())
        * (1.0 - 0.5 * graph.max_landmark())
        * (1.0 - 0.3 * graph.max_art())
        * (1.0 - 0.3 * graph.max_historic())
        * (1.0 - 0.3 * graph.max_bridge());
    close(min_multiplier(&graph, &fields, &weights), discounts, 1e-12);
}

#[test]
fn the_search_matches_dijkstra_across_scenic_weights() {
    let upper = EdgeSpec {
        landmark: byte(0.8),
        art: byte(0.6),
        ..bare()
    };
    let lower = EdgeSpec {
        highway: byte(0.7),
        ..bare()
    };
    let (graph, start, dest) = diamond(&upper, &lower, EVEN, EVEN);
    let fields = RouteFields::default();
    let grid = [0.0, 0.5, 1.0];
    for tree in grid {
        for landmark in grid {
            for art in grid {
                for highway in grid {
                    let weights = Weights {
                        tree,
                        landmark,
                        art,
                        highway,
                        ..no_pref()
                    };
                    let result = route(&graph, &fields, &start, &dest, &weights)
                        .expect("the diamond is connected");
                    close(
                        effective_cost(&graph, &fields, &result, &weights),
                        dijkstra_cost(&graph, &fields, &start, &dest, &weights),
                        1e-3,
                    );
                }
            }
        }
    }
}

#[test]
fn a_strong_discount_steers_onto_a_longer_path() {
    let fields = RouteFields::default();
    let cases: [(EdgeSpec, Weights); 4] = [
        (
            EdgeSpec {
                landmark: byte(0.9),
                ..bare()
            },
            Weights {
                landmark: 1.0,
                ..no_pref()
            },
        ),
        (
            EdgeSpec {
                commercial: byte(0.9),
                ..bare()
            },
            Weights {
                commercial: 1.0,
                ..no_pref()
            },
        ),
        (
            EdgeSpec {
                historic: byte(0.9),
                ..bare()
            },
            Weights {
                historic: 1.0,
                ..no_pref()
            },
        ),
        (
            EdgeSpec {
                bridge: byte(0.9),
                ..bare()
            },
            Weights {
                bridge: 1.0,
                ..no_pref()
            },
        ),
    ];
    for (upper, weights) in cases {
        let (graph, start, dest) = diamond(&upper, &bare(), FAR, NEAR);
        assert!(!upper_taken(&route(
            &graph,
            &fields,
            &start,
            &dest,
            &no_pref()
        )));
        assert!(upper_taken(&route(
            &graph, &fields, &start, &dest, &weights
        )));
    }
}

#[test]
fn a_penalty_steers_off_a_shorter_path() {
    let fields = RouteFields::default();
    let cases: [(EdgeSpec, Weights); 2] = [
        (
            EdgeSpec {
                industrial: byte(0.9),
                ..bare()
            },
            Weights {
                industrial: 1.0,
                ..no_pref()
            },
        ),
        (
            EdgeSpec {
                highway: byte(0.9),
                ..bare()
            },
            Weights {
                highway: 1.0,
                ..no_pref()
            },
        ),
    ];
    for (upper, weights) in cases {
        let (graph, start, dest) = diamond(&upper, &bare(), NEAR, EVEN);
        assert!(upper_taken(&route(
            &graph,
            &fields,
            &start,
            &dest,
            &no_pref()
        )));
        assert!(!upper_taken(&route(
            &graph, &fields, &start, &dest, &weights
        )));
    }
}

#[test]
fn only_the_top_of_the_highway_slider_pays_for_a_long_detour() {
    let upper = EdgeSpec {
        highway: byte(0.9),
        ..bare()
    };
    let (graph, start, dest) = diamond(&upper, &bare(), NEAR, 0.003);
    let fields = RouteFields::default();
    let highway = |highway: f64| Weights {
        highway,
        ..no_pref()
    };
    for weight in [0.0, DEFAULT_HIGHWAY_WEIGHT, 1.0] {
        assert!(upper_taken(&route(
            &graph,
            &fields,
            &start,
            &dest,
            &highway(weight)
        )));
    }
    assert!(!upper_taken(&route(
        &graph,
        &fields,
        &start,
        &dest,
        &highway(MAX_HIGHWAY_WEIGHT)
    )));
}

#[test]
fn a_saturated_discount_keeps_a_positive_floor_under_every_edge() {
    let fields = RouteFields::default();
    let cases: [(EdgeSpec, Weights); 2] = [
        (
            EdgeSpec {
                historic: byte(1.0),
                ..bare()
            },
            Weights {
                historic: 1.0,
                ..no_pref()
            },
        ),
        (
            EdgeSpec {
                bridge: byte(1.0),
                ..bare()
            },
            Weights {
                bridge: 1.0,
                ..no_pref()
            },
        ),
    ];
    for (attrs, full) in cases {
        let (graph, start, dest) = diamond(&attrs, &attrs, EVEN, EVEN);
        assert!(graph.max_historic() < 1.0 && graph.max_bridge() < 1.0);
        let floor = min_multiplier(&graph, &fields, &full);
        assert!(floor > 0.0);
        for edge in 0..graph.edge_count() {
            assert!(multiplier(&graph, &fields, edge, &full) >= floor - 1e-12);
        }
        let result = route(&graph, &fields, &start, &dest, &full).expect("connected");
        close(
            effective_cost(&graph, &fields, &result, &full),
            dijkstra_cost(&graph, &fields, &start, &dest, &full),
            1e-3,
        );
    }
}

fn quantized(attr: f64) -> f64 {
    (attr * 128.0).round() / 128.0
}

/// A field whose bucket reads one of `rows` at a solar intensity; attributes quantize as baked.
fn shade_schedule(rows: &[Vec<f64>], at: impl Fn(usize) -> (usize, f64)) -> ShadeField {
    let rows: Vec<Vec<i8>> = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|&attr| (attr * 128.0).round() as i8)
                .collect()
        })
        .collect();
    let max_abs = rows
        .iter()
        .flatten()
        .map(|&attr| f64::from(attr).abs() / 128.0)
        .fold(0.0, f64::max);
    let (row_of, blended): (Vec<usize>, Vec<f64>) = (0..SCHEDULE_BUCKETS)
        .map(|bucket| {
            let (row, intensity) = at(bucket);
            (row, quantized(intensity))
        })
        .unzip();
    ShadeField {
        rows,
        bin_a: row_of.iter().copied().map(Some).collect(),
        bin_b: row_of,
        weight_a: vec![1.0 / 128.0; SCHEDULE_BUCKETS],
        weight_b: vec![0.0; SCHEDULE_BUCKETS],
        blended,
        max_abs,
    }
}

/// The same attributes all walk long, at an intensity of the greatest one.
fn constant_shade(attrs: &[f64]) -> ShadeField {
    let peak = attrs
        .iter()
        .map(|&attr| quantized(attr).abs())
        .fold(0.0, f64::max);
    shade_schedule(&[attrs.to_vec()], |_| (0, peak))
}

fn shaded(shade: ShadeField) -> RouteFields {
    RouteFields {
        shade: Some(shade),
        ..RouteFields::default()
    }
}

fn shade(weight: f64) -> Weights {
    Weights {
        shade: weight,
        ..no_pref()
    }
}

// Edges 1 and 2 sunlit at `upper`, 3 and 4 at `lower`.
fn diamond_shade(upper: f64, lower: f64) -> ShadeField {
    constant_shade(&[0.0, upper, upper, lower, lower, 0.0])
}

#[test]
fn the_shade_weight_discounts_one_sign_and_prices_the_other() {
    let (graph, _, _) = diamond(&bare(), &bare(), EVEN, EVEN);
    let fields = shaded(diamond_shade(0.5, -0.5));
    let (sunlit, shady) = (1, 3);
    close(
        multiplier(&graph, &fields, sunlit, &shade(0.75)),
        1.0 - 0.75 * 0.5,
        1e-6,
    );
    close(
        multiplier(&graph, &fields, shady, &shade(0.75)),
        1.0 + 0.75 * 0.5,
        1e-6,
    );
    close(
        multiplier(&graph, &fields, shady, &shade(-0.75)),
        1.0 - 0.75 * 0.5,
        1e-6,
    );
    close(
        multiplier(&graph, &fields, sunlit, &shade(-0.75)),
        1.0 + 0.75 * 0.5,
        1e-6,
    );
}

#[test]
fn the_search_matches_dijkstra_at_either_shade_sign() {
    let (graph, start, dest) = diamond(&bare(), &bare(), EVEN, EVEN);
    let fields = shaded(diamond_shade(0.7, -0.7));
    for weight in [-1.0, -0.5, 0.0, 0.5, 1.0] {
        let result = route(&graph, &fields, &start, &dest, &shade(weight)).expect("connected");
        close(
            effective_cost(&graph, &fields, &result, &shade(weight)),
            dijkstra_cost(&graph, &fields, &start, &dest, &shade(weight)),
            1e-3,
        );
    }
}

#[test]
fn the_signed_shade_weight_steers_toward_sun_or_shade() {
    let (graph, start, dest) = diamond(&bare(), &bare(), FAR, NEAR);
    let fields = shaded(diamond_shade(0.9, -0.9));
    assert!(!upper_taken(&route(
        &graph,
        &fields,
        &start,
        &dest,
        &no_pref()
    )));
    assert!(upper_taken(&route(
        &graph,
        &fields,
        &start,
        &dest,
        &shade(1.0)
    )));
    assert!(!upper_taken(&route(
        &graph,
        &fields,
        &start,
        &dest,
        &shade(-1.0)
    )));
}

#[test]
fn the_sun_moving_during_a_long_walk_flips_a_late_choice() {
    // Equal branches past a ~1.3 km stem, so the walk reaches the fork long after the sun flips.
    let graph = located(
        &[
            (0.0, 0.0),
            (0.0, 0.015),
            (0.001, 0.018),
            (-0.001, 0.018),
            (0.0, 0.021),
            (0.0, 0.0215),
        ],
        vec![
            joined(0, 1, &bare()),
            joined(1, 2, &bare()),
            joined(2, 4, &bare()),
            joined(1, 3, &bare()),
            joined(3, 4, &bare()),
            joined(4, 5, &bare()),
        ],
    );
    let (start, dest) = (snap_at(&graph, 0, 0), snap_at(&graph, 4, 5));
    let (upper, lower) = ([1, 2], [3, 4]);
    let departure = vec![0.0, 0.5, 0.5, -0.5, -0.5, 0.0];
    let flipped = vec![0.0, -0.5, -0.5, 0.5, 0.5, 0.0];
    let frozen = route(
        &graph,
        &shaded(constant_shade(&departure)),
        &start,
        &dest,
        &shade(1.0),
    );
    assert!(takes(&frozen, &upper) && !takes(&frozen, &lower));
    // Flips at the second bucket, 600 s in.
    let moving = shade_schedule(&[departure, flipped], |bucket| {
        (usize::from(bucket >= 2), 0.5)
    });
    let advanced = route(&graph, &shaded(moving), &start, &dest, &shade(1.0));
    assert!(takes(&advanced, &lower) && !takes(&advanced, &upper));
}

#[test]
fn the_shade_floor_stays_positive_at_either_extreme() {
    let (graph, _, _) = diamond(&bare(), &bare(), EVEN, EVEN);
    let fields = shaded(constant_shade(&[127.0 / 128.0]));
    for weight in [1.0, -1.0] {
        let floor = min_multiplier(&graph, &fields, &shade(weight));
        close(floor, 1.0 - 127.0 / 128.0, 1e-12);
        assert!(floor > 0.0);
    }
}

const TUNNEL_EDGE: usize = 1;
const SUN_BY_BIN: [f64; 4] = [0.9, 0.7, 0.4, 0.0];
const BIN_SECONDS: f64 = 1800.0;

/// Three ~111 m edges, the middle one a tunnel, every edge baked fully sunlit as the sun sets.
fn tunnel(is_tunnel: bool) -> (Graph, RouteFields) {
    let graph = located(
        &[(0.0, 0.0), (0.001, 0.0), (0.002, 0.0), (0.003, 0.0)],
        vec![
            joined(0, 1, &bare()),
            EdgeSpec {
                flags: if is_tunnel { TUNNEL_FLAG } else { 0 },
                ..joined(1, 2, &bare())
            },
            joined(2, 3, &bare()),
        ],
    );
    let rows: Vec<Vec<f64>> = SUN_BY_BIN.iter().map(|&sun| vec![sun; 3]).collect();
    let buckets_per_bin = (BIN_SECONDS / 300.0) as usize;
    let dusk = shade_schedule(&rows, |bucket| {
        let bin = (bucket / buckets_per_bin).min(SUN_BY_BIN.len() - 1);
        (bin, SUN_BY_BIN[bin])
    });
    (graph, shaded(dusk))
}

#[test]
fn a_tunnel_is_sheltered_with_no_scaffolding_feed() {
    let (graph, fields) = tunnel(true);
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    assert!(fields.sheds.is_none());
    assert_eq!(network.shelter_attr(TUNNEL_EDGE, 0.0), TUNNEL_SHELTER);
    const { assert!(TUNNEL_SHELTER < 1.0) };
    assert_eq!(network.shelter_attr(0, 0.0), 0.0);
    assert_eq!(graph.bridge(TUNNEL_EDGE), 0);
}

#[test]
fn no_sun_reaches_a_tunnel_at_any_point_in_the_walk() {
    let (graph, fields) = tunnel(true);
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    let field = fields.shade.as_ref().expect("a shade field");
    for bin in 0..4 {
        let elapsed = bin as f64 * BIN_SECONDS;
        let attr = network.shade_attr(TUNNEL_EDGE, elapsed, 0.0);
        assert_eq!(attr, -field.intensity_at(elapsed));
        assert_eq!(
            network.shade_attr(0, elapsed, 0.0),
            field.intensity_at(elapsed)
        );
        assert!(attr.abs() <= field.max_abs());
    }
}

#[test]
fn the_shelter_bound_rises_only_where_there_is_a_tunnel() {
    let (graph, fields) = tunnel(true);
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    assert_eq!(network.max_shelter(), TUNNEL_SHELTER);
    let (bare_graph, bare_fields) = tunnel(false);
    let network = Network {
        graph: &bare_graph,
        fields: &bare_fields,
    };
    assert_eq!(network.max_shelter(), 0.0);
}

#[test]
fn the_multiplier_floor_bounds_a_tunnel_from_below() {
    let (graph, fields) = tunnel(true);
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    for shelter in [0.0, 0.5, 1.0] {
        for shade in [-1.0, 0.0, 1.0] {
            let weights = Weights {
                shelter,
                shade,
                ..no_pref()
            };
            let floor = network.min_multiplier(&weights);
            for edge in 0..graph.edge_count() {
                for bin in 0..3 {
                    let elapsed = bin as f64 * BIN_SECONDS;
                    assert!(network.edge_multiplier(edge, &weights, elapsed) >= floor - 1e-12);
                }
            }
        }
    }
}

#[test]
fn a_trip_through_a_tunnel_reads_on_the_shelter_and_sun_chips() {
    let (graph, fields) = tunnel(true);
    let (start, dest) = (snap_at(&graph, 0, 0), snap_at(&graph, 3, 2));
    let result = route(&graph, &fields, &start, &dest, &no_pref()).expect("connected");
    let edges: Vec<usize> = result.steps.iter().map(|step| step.edge).collect();
    assert_eq!(edges, [0, 1, 2]);
    close(result.factors.shelter, TUNNEL_SHELTER / 3.0, 1e-6);
    close(result.factors.shade, 2.0 / 3.0, 1e-6);
    assert_eq!(result.factors.bridge, 0.0);

    let (bare_graph, bare_fields) = tunnel(false);
    let sunlit = route(&bare_graph, &bare_fields, &start, &dest, &no_pref()).expect("connected");
    assert_eq!(sunlit.factors.shelter, 0.0);
    close(sunlit.factors.shade, 1.0, 1e-6);
}

const NOW: f64 = 1_792_022_400_000.0;
// The straight way and the bowed one, about 2% longer.
const STRAIGHT: [usize; 2] = [0, 1];
const BOWED: [usize; 2] = [2, 3];

fn walk_graph() -> Graph {
    let pairs = [(0, 1), (1, 3), (0, 2), (2, 3)];
    let edges = pairs
        .iter()
        .enumerate()
        .map(|(edge, &(a, b))| EdgeSpec {
            source_id: 1000 + edge as u32,
            ..joined(a, b, &bare())
        })
        .collect();
    located(
        &[
            (0.001, 0.001),
            (0.001, 0.003),
            (0.0013, 0.003),
            (0.001, 0.005),
        ],
        edges,
    )
}

fn familiar_field(graph: &Graph, edges: &[usize], weight: f64) -> Option<FamiliarField> {
    let records = edges
        .iter()
        .filter_map(|&edge| graph.durable_key(edge))
        .map(|key| (key, WalkRecord { weight, at: NOW }))
        .collect();
    FamiliarField::build(graph, &records, NOW)
}

fn familiar(weight: f64) -> Weights {
    Weights {
        familiar: weight,
        ..no_pref()
    }
}

#[test]
fn a_walk_weight_halves_every_half_life_and_never_grows_by_waiting() {
    let record = WalkRecord {
        weight: 4.0,
        at: NOW,
    };
    assert_eq!(record.decayed(NOW), 4.0);
    close(record.decayed(NOW + WALK_HALF_LIFE_MS), 2.0, 1e-12);
    close(record.decayed(NOW + 3.0 * WALK_HALF_LIFE_MS), 0.5, 1e-12);
    assert_eq!(record.decayed(NOW - WALK_HALF_LIFE_MS), 4.0);
}

#[test]
fn a_sighting_decays_what_was_there_then_adds_one() {
    let first = WalkRecord::sighted(None, NOW);
    assert_eq!(
        first,
        WalkRecord {
            weight: 1.0,
            at: NOW
        }
    );
    let later = WalkRecord::sighted(Some(&first), NOW + WALK_HALF_LIFE_MS);
    close(later.weight, 1.5, 1e-12);
    assert_eq!(later.at, NOW + WALK_HALF_LIFE_MS);
}

#[test]
fn one_pass_reads_full_and_half_after_thirty_days() {
    let pass = WalkRecord::sighted(None, NOW);
    assert_eq!(familiarity(pass.decayed(NOW)), 1.0);
    let month = 30.0 * 24.0 * 60.0 * 60.0 * 1000.0;
    assert_eq!(familiarity(pass.decayed(NOW + month)), 0.5);
    assert_eq!(familiarity(0.0), 0.0);
    assert_eq!(familiarity(1e9), 1.0);
}

#[test]
fn the_familiar_byte_caps_at_254_so_no_street_is_free() {
    assert_eq!(familiar_byte(1.0), 254);
    assert_eq!(familiar_byte(1e9), 254);
    assert_eq!(familiar_byte(0.5), 128);
    assert_eq!(familiar_byte(0.0), 0);
}

#[test]
fn the_field_lands_each_record_on_its_durable_key() {
    let graph = walk_graph();
    let field = familiar_field(&graph, &BOWED, 1.0).expect("a field");
    for edge in BOWED {
        assert_eq!(field.byte(edge), familiar_byte(1.0));
    }
    for edge in STRAIGHT {
        assert_eq!(field.byte(edge), 0);
    }
    assert_eq!(
        field.max_attr(),
        FAMILIAR_REACH * (f64::from(familiar_byte(1.0)) / 255.0)
    );
}

#[test]
fn no_records_or_only_faded_ones_build_no_field() {
    let graph = walk_graph();
    assert!(FamiliarField::build(&graph, &HashMap::new(), NOW).is_none());
    assert!(familiar_field(&graph, &[0], 0.0).is_none());
}

#[test]
fn a_neutral_familiar_weight_is_exactly_one_everywhere() {
    let graph = walk_graph();
    let fields = RouteFields {
        familiar: familiar_field(&graph, &BOWED, 50.0),
        ..RouteFields::default()
    };
    for edge in 0..graph.edge_count() {
        assert_eq!(multiplier(&graph, &fields, edge, &familiar(0.0)), 1.0);
    }
    assert_eq!(min_multiplier(&graph, &fields, &familiar(0.0)), 1.0);
}

#[test]
fn the_familiar_multiplier_stays_within_half_to_one_and_a_half() {
    let graph = walk_graph();
    let fields = RouteFields {
        familiar: familiar_field(&graph, &BOWED, 1e9),
        ..RouteFields::default()
    };
    let (walked, fresh) = (BOWED[0], STRAIGHT[0]);
    let known = multiplier(&graph, &fields, walked, &familiar(1.0));
    let avoided = multiplier(&graph, &fields, walked, &familiar(-1.0));
    assert!(known > 1.0 - FAMILIAR_REACH && known < 1.0);
    assert!(avoided > 1.0 && avoided < 1.0 + FAMILIAR_REACH);
    assert_eq!(multiplier(&graph, &fields, fresh, &familiar(1.0)), 1.0);
    assert_eq!(multiplier(&graph, &fields, fresh, &familiar(-1.0)), 1.0);
}

#[test]
fn the_floor_bounds_familiar_edges_and_preferring_new_streets_leaves_it() {
    let graph = walk_graph();
    let fields = RouteFields {
        familiar: familiar_field(&graph, &BOWED, 3.0),
        ..RouteFields::default()
    };
    let network = Network {
        graph: &graph,
        fields: &fields,
    };
    for weight in [-1.0, -0.5, 0.5, 1.0] {
        let floor = network.min_multiplier(&familiar(weight));
        for edge in 0..graph.edge_count() {
            assert!(network.edge_multiplier(edge, &familiar(weight), 0.0) >= floor);
        }
    }
    assert_eq!(
        network.walk_seconds_coeff(&familiar(-1.0)),
        network.walk_seconds_coeff(&no_pref())
    );
}

#[test]
fn a_route_reads_its_familiarity_weighted_walked_share() {
    let graph = walk_graph();
    let (start, dest) = (snap_at(&graph, 0, 0), snap_at(&graph, 3, 1));
    let fields = RouteFields {
        familiar: familiar_field(&graph, &STRAIGHT, 1.0),
        ..RouteFields::default()
    };
    let walked = route(&graph, &fields, &start, &dest, &no_pref()).expect("connected");
    assert!(
        walked
            .steps
            .iter()
            .all(|step| STRAIGHT.contains(&step.edge))
    );
    close(walked.familiar, f64::from(familiar_byte(1.0)) / 255.0, 1e-6);
    let fresh = route(&graph, &RouteFields::default(), &start, &dest, &no_pref());
    assert_eq!(fresh.map(|result| result.familiar), Some(0.0));
}

/// The far corner is 3 km direct but 2.05 km via the pair.
fn estimate_graph() -> Graph {
    build(&GraphSpec {
        nodes: vec![NodeSpec::default(); 3],
        edges: vec![
            EdgeSpec::walk(0, 1, 2_000.0),
            EdgeSpec::walk(1, 2, 50.0),
            EdgeSpec::walk(0, 2, 3_000.0),
        ],
        ..GraphSpec::default()
    })
}

fn at_node_zero() -> Snap {
    Snap {
        edge: 0,
        meters_from_a: 0.0,
        point: LatLng { lat: 0.0, lng: 0.0 },
        distance_meters: 0.0,
        component: 0,
    }
}

#[test]
fn an_uncapped_estimate_is_the_network_distance() {
    let meters = network_meters_to(&estimate_graph(), &at_node_zero(), f64::INFINITY);
    assert_eq!(meters, [0.0, 2_000.0, 2_050.0]);
}

#[test]
fn a_node_past_the_radius_is_left_to_the_straight_line() {
    // Far enough to settle the destination's own corner and nothing beyond it.
    let meters = network_meters_to(&estimate_graph(), &at_node_zero(), 1_900.0);
    // Keeping the unsettled 3 km would claim 950 m of walking that isn't there.
    assert_eq!(meters, [0.0, f32::INFINITY, f32::INFINITY]);
}

fn pollen_levels(slot_zero: f64, slot_four: f64) -> [f64; SLOTS] {
    let mut levels = [0.0; SLOTS];
    levels[0] = slot_zero;
    levels[4] = slot_four;
    levels
}

/// Slot 0 heavy on the short upper way, slot 4 light everywhere.
fn pollen_fields(slot_zero: f64, slot_four: f64) -> RouteFields {
    let rows = [(0, vec![0, 220, 220, 0, 0, 0]), (4, vec![40; 6])];
    RouteFields {
        pollen: Some(PollenField::composite(
            &rows,
            &pollen_levels(slot_zero, slot_four),
            6,
        )),
        ..RouteFields::default()
    }
}

fn pollen_fork() -> (Graph, Snap, Snap) {
    diamond(&bare(), &bare(), 0.0005, 0.001)
}

fn pollen(weight: f64) -> Weights {
    Weights {
        pollen: weight,
        ..no_pref()
    }
}

#[test]
fn the_pollen_weight_turns_a_fork_away_and_zero_changes_nothing() {
    let (graph, start, dest) = pollen_fork();
    let fields = pollen_fields(1.0, 1.0);
    let unweighted = RouteFields::default();
    assert!(upper_taken(&route(
        &graph,
        &unweighted,
        &start,
        &dest,
        &no_pref()
    )));
    assert!(upper_taken(&route(
        &graph,
        &fields,
        &start,
        &dest,
        &no_pref()
    )));
    assert!(!upper_taken(&route(
        &graph,
        &fields,
        &start,
        &dest,
        &pollen(MAX_POLLEN_WEIGHT)
    )));
}

#[test]
fn the_pollen_chip_falls_when_the_route_walks_round() {
    let (graph, start, dest) = pollen_fork();
    let fields = pollen_fields(1.0, 1.0);
    let plain = route(&graph, &fields, &start, &dest, &no_pref()).expect("connected");
    let avoided =
        route(&graph, &fields, &start, &dest, &pollen(MAX_POLLEN_WEIGHT)).expect("connected");
    assert!(avoided.factors.pollen < plain.factors.pollen);
}

#[test]
fn a_switched_off_tree_drops_its_charge_and_out_of_season_is_neutral() {
    let (graph, start, dest) = pollen_fork();
    let weights = pollen(MAX_POLLEN_WEIGHT);
    assert!(upper_taken(&route(
        &graph,
        &pollen_fields(0.0, 1.0),
        &start,
        &dest,
        &weights
    )));
    let dormant = pollen_fields(0.0, 0.0);
    for edge in 0..graph.edge_count() {
        assert_eq!(multiplier(&graph, &dormant, edge, &weights), 1.0);
    }
}

#[test]
fn the_pollen_weight_never_lowers_the_floor() {
    let (graph, _, _) = pollen_fork();
    let fields = pollen_fields(1.0, 1.0);
    assert_eq!(
        min_multiplier(&graph, &fields, &pollen(MAX_POLLEN_WEIGHT)),
        min_multiplier(&graph, &fields, &no_pref())
    );
}

#[test]
fn a_ride_is_never_charged_pollen() {
    let graph = located(
        &[(0.0, 0.0), (0.0, 0.01)],
        vec![EdgeSpec {
            kind: KIND_RIDE,
            duration_seconds: 120,
            ..joined(0, 1, &bare())
        }],
    );
    let unweighted = RouteFields::default();
    let plain = Network {
        graph: &graph,
        fields: &unweighted,
    }
    .eff_seconds(0, &no_pref(), 0.0, 0);
    let fields = RouteFields {
        pollen: Some(PollenField::composite(
            &[(0, vec![255])],
            &pollen_levels(1e6, 0.0),
            1,
        )),
        ..RouteFields::default()
    };
    assert_eq!(
        fields.pollen.as_ref().map(|field| field.row()[0]),
        Some(255)
    );
    let charged = Network {
        graph: &graph,
        fields: &fields,
    }
    .eff_seconds(0, &pollen(MAX_POLLEN_WEIGHT), 0.0, 0);
    assert_eq!(charged, plain);
}

#[test]
fn an_edge_charge_is_the_map_formula_on_the_same_bytes() {
    let bytes = [(0, 90), (4, 200), (7, 30), (11, 160)];
    let mut levels = [0.0; SLOTS];
    for (slot, level) in [(0, 0.6), (4, 0.3), (7, 1.0), (11, 0.8)] {
        levels[slot] = level;
    }
    let map_total: f64 = bytes
        .iter()
        .map(|&(slot, byte)| dequantize(byte, full_scale(slot)) * levels[slot])
        .sum();
    let rows: Vec<(usize, Vec<u8>)> = bytes
        .iter()
        .map(|&(slot, byte)| (slot, vec![byte]))
        .collect();
    let field = PollenField::composite(&rows, &levels, 1);
    close(
        field.attr_at(0, 0.0),
        (map_total / DISPLAY_FULL).min(1.0),
        0.005,
    );
}

#[test]
fn a_pollen_row_for_another_graph_or_slot_is_refused() {
    let mut bytes = b"PLNE".to_vec();
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend([4, 1]);
    bytes.extend(3_u32.to_le_bytes());
    bytes.extend([0, 0, 0]);
    assert_eq!(decode_pollen_row(&bytes, 4, 3).map(|row| row.len()), Ok(3));
    let wrong_graph = decode_pollen_row(&bytes, 4, 4).map_err(|error| error.to_string());
    assert!(wrong_graph.is_err_and(|message| message.contains("3 edges")));
    let wrong_slot = decode_pollen_row(&bytes, 5, 3).map_err(|error| error.to_string());
    assert!(wrong_slot.is_err_and(|message| message.contains("slot 4")));
}

fn mid_month(month: u32) -> LocalClock {
    LocalClock {
        year: 2026,
        month,
        day: 15,
        seconds_of_day: 0,
        epoch_ms: 0,
    }
}

/// Decks over edges at a coverage, with the sun overhead so a deck shades all it covers.
fn shed_field(graph: &Graph, decks: &[(usize, f64)], rain_tau: f64) -> ShedField {
    let mut coverage = vec![0_u8; graph.edge_count()];
    let mut depth = HashMap::new();
    for &(edge, covered) in decks {
        coverage[edge] = byte(covered);
        depth.insert(edge, (DEFAULT_DECK_DEPTH_METERS, 0.0));
    }
    let max_coverage = f64::from(coverage.iter().copied().max().unwrap_or(0)) / 255.0;
    ShedField {
        coverage,
        depth,
        translate: vec![0.0; SCHEDULE_BUCKETS],
        sun_azimuth: vec![0.0; SCHEDULE_BUCKETS],
        rain_tau,
        max_coverage,
    }
}

struct Decked {
    graph: Graph,
    fields: RouteFields,
    start: Snap,
    dest: Snap,
}

impl Decked {
    /// A diamond whose upper way is decked at `upper_shed` and lower at `lower_shed`, in July.
    fn new(
        upper: (&EdgeSpec, f64),
        lower: (&EdgeSpec, f64),
        upper_lat: f64,
        lower_lat: f64,
    ) -> Self {
        Self::on(upper, lower, upper_lat, lower_lat, &mid_month(7))
    }

    fn on(
        (upper, upper_shed): (&EdgeSpec, f64),
        (lower, lower_shed): (&EdgeSpec, f64),
        upper_lat: f64,
        lower_lat: f64,
        day: &LocalClock,
    ) -> Self {
        let (graph, start, dest) = diamond(upper, lower, upper_lat, lower_lat);
        let decks: Vec<(usize, f64)> = [
            (1, upper_shed),
            (2, upper_shed),
            (3, lower_shed),
            (4, lower_shed),
        ]
        .into_iter()
        .filter(|&(_, covered)| covered > 0.0)
        .collect();
        let fields = RouteFields {
            sheds: Some(shed_field(&graph, &decks, rain_tau(day, false))),
            ..RouteFields::default()
        };
        Self {
            graph,
            fields,
            start,
            dest,
        }
    }

    fn sunlit(mut self, attr: f64) -> Self {
        self.fields.shade = Some(constant_shade(&vec![attr; self.graph.edge_count()]));
        self
    }

    fn multiplier(&self, edge: usize, weights: &Weights) -> f64 {
        multiplier(&self.graph, &self.fields, edge, weights)
    }

    fn route(&self, weights: &Weights) -> Option<RouteResult> {
        route(&self.graph, &self.fields, &self.start, &self.dest, weights)
    }

    fn shed(&self, edge: usize) -> f64 {
        self.fields
            .sheds
            .as_ref()
            .map_or(0.0, |sheds| sheds.coverage(edge))
    }

    fn tau(&self) -> f64 {
        self.fields.sheds.as_ref().map_or(0.0, ShedField::rain_tau)
    }
}

fn shelter(weight: f64) -> Weights {
    Weights {
        shelter: weight,
        ..no_pref()
    }
}

fn avoiding(weights: Weights) -> Weights {
    Weights {
        allow_sheds: false,
        ..weights
    }
}

fn canopy(fraction: f64) -> EdgeSpec {
    EdgeSpec {
        direct_canopy: byte(fraction),
        ..bare()
    }
}

#[test]
fn a_deck_shades_its_share_whatever_the_sun() {
    let decked = Decked::new((&bare(), 0.5), (&bare(), 0.0), EVEN, EVEN).sunlit(0.8);
    let sunlit = quantized(0.8);
    let half = decked.shed(1);
    close(
        decked.multiplier(1, &shade(-1.0)),
        1.0 + sunlit * (1.0 - 2.0 * half),
        1e-12,
    );
    close(decked.multiplier(3, &shade(-1.0)), 1.0 + sunlit, 1e-12);
    // Composited, not summed, so a deck over shade bottoms out at fully shaded.
    let covered = Decked::new((&bare(), 1.0), (&bare(), 0.0), EVEN, EVEN).sunlit(-0.8);
    close(covered.multiplier(1, &shade(-1.0)), 1.0 - sunlit, 1e-12);
}

#[test]
fn a_sun_preference_walks_round_scaffolding_and_a_shade_one_under_it() {
    let decked = Decked::new((&bare(), 1.0), (&bare(), 0.0), EVEN, 0.0013).sunlit(0.8);
    assert!(upper_taken(&decked.route(&no_pref())));
    assert!(upper_taken(&decked.route(&shade(-1.0))));
    assert!(!upper_taken(&decked.route(&shade(1.0))));
}

#[test]
fn shelter_is_the_deck_plus_the_canopy_it_leaves_uncovered() {
    let decked = Decked::new((&canopy(0.5), 0.4), (&canopy(1.0), 0.0), EVEN, EVEN);
    let (tau, shed) = (decked.tau(), decked.shed(1));
    let expected = shed + tau * share(decked.graph.direct_canopy(1)) * (1.0 - shed);
    close(decked.multiplier(1, &shelter(1.0)), 1.0 - expected, 1e-12);
    close(
        decked.multiplier(3, &shelter(1.0)),
        1.0 - tau * share(decked.graph.direct_canopy(3)),
        1e-12,
    );
}

#[test]
fn a_route_reports_the_shelter_it_walked_under() {
    let mut decked = Decked::new((&canopy(0.5), 0.4), (&canopy(1.0), 0.0), EVEN, 0.0013);
    let result = decked.route(&shelter(1.0)).expect("connected");
    assert!(upper_taken(&Some(result.clone())));
    let tau = decked.tau();
    let sheltered: f64 = result
        .steps
        .iter()
        .map(|step| {
            let shed = decked.shed(step.edge);
            let canopy = share(decked.graph.direct_canopy(step.edge));
            (shed + tau * canopy * (1.0 - shed)) * step.length_meters
        })
        .sum();
    close(
        result.factors.shelter,
        sheltered / result.walk_meters,
        1e-12,
    );
    assert!(result.factors.shelter > tau * 0.5);
    decked.fields.sheds = None;
    let unsheltered = decked.route(&no_pref()).expect("connected");
    assert_eq!(unsheltered.factors.shelter, 0.0);
}

#[test]
fn the_canopy_half_of_shelter_is_seasonal_and_the_deck_half_is_not() {
    let summer = Decked::on(
        (&canopy(1.0), 0.0),
        (&bare(), 1.0),
        EVEN,
        EVEN,
        &mid_month(7),
    );
    let winter = Decked::on(
        (&canopy(1.0), 0.0),
        (&bare(), 1.0),
        EVEN,
        EVEN,
        &mid_month(1),
    );
    assert!(summer.tau() > winter.tau());
    assert!(winter.multiplier(1, &shelter(1.0)) > summer.multiplier(1, &shelter(1.0)));
    close(
        winter.multiplier(3, &shelter(1.0)),
        summer.multiplier(3, &shelter(1.0)),
        1e-12,
    );
}

#[test]
fn an_evergreen_canopy_shelters_alike_in_january_and_july() {
    let (graph, _, _) = diamond(&canopy(1.0), &bare(), EVEN, EVEN);
    let [july, january] = [7, 1].map(|month| {
        let fields = RouteFields {
            sheds: Some(ShedField::without_decks(&graph, &mid_month(month), true)),
            ..RouteFields::default()
        };
        multiplier(&graph, &fields, 1, &shelter(1.0))
    });
    assert_eq!(july, january);
    let evergreen = ShedField::without_decks(&graph, &mid_month(1), true);
    assert_eq!(evergreen.rain_tau(), rain_tau(&mid_month(7), false));
}

#[test]
fn a_shelter_preference_walks_the_decked_way_in_either_season() {
    for month in [7, 1] {
        let decked = Decked::on(
            (&bare(), 1.0),
            (&bare(), 0.0),
            0.0016,
            EVEN,
            &mid_month(month),
        );
        assert!(!upper_taken(&decked.route(&no_pref())), "month {month}");
        assert!(upper_taken(&decked.route(&shelter(1.0))), "month {month}");
    }
}

#[test]
fn the_avoid_penalty_is_per_meter_of_deck() {
    let decked = Decked::new((&bare(), 0.1), (&bare(), 1.0), EVEN, EVEN);
    for edge in [1, 3] {
        close(
            decked.multiplier(edge, &avoiding(no_pref())),
            1.0 + SHED_AVOID_PENALTY * decked.shed(edge),
            1e-12,
        );
    }
}

#[test]
fn an_avoided_deck_still_shades_and_shelters() {
    let leafy = EdgeSpec {
        cover: byte(1.0),
        direct_canopy: byte(1.0),
        ..bare()
    };
    let decked = Decked::new((&leafy, 0.5), (&leafy, 0.0), EVEN, EVEN).sunlit(0.8);
    let tempting = Weights {
        tree: 1.0,
        shelter: 1.0,
        shade: -1.0,
        ..no_pref()
    };
    let allowed = decked.multiplier(1, &tempting);
    let shed = decked.shed(1);
    close(
        decked.multiplier(1, &avoiding(tempting)),
        allowed * (1.0 - shed) + shed + SHED_AVOID_PENALTY * shed,
        1e-12,
    );
    assert!(decked.multiplier(1, &avoiding(tempting)) > decked.multiplier(3, &avoiding(tempting)));
}

#[test]
fn avoiding_buys_a_long_detour_but_concedes_past_the_penalty() {
    let decked = Decked::new((&bare(), 1.0), (&bare(), 0.0), NEAR, 0.006);
    let direct = decked.route(&no_pref()).expect("connected");
    let avoided = decked.route(&avoiding(no_pref())).expect("connected");
    assert!(upper_taken(&Some(direct.clone())));
    assert!(!upper_taken(&Some(avoided.clone())));
    assert!(avoided.walk_meters / direct.walk_meters > 4.0);
    // Soft-infinite on purpose: past the penalty's worth of walking the deck is cheaper.
    let hopeless = Decked::new((&bare(), 1.0), (&bare(), 0.0), NEAR, 0.04);
    let conceded = hopeless.route(&avoiding(no_pref()));
    assert!(upper_taken(&conceded));
    assert!(conceded.is_some_and(|result| result.walk_meters.is_finite()));
}

#[test]
fn a_decked_edge_never_costs_less_than_the_same_edge_bare() {
    let leafy = EdgeSpec {
        cover: byte(1.0),
        direct_canopy: byte(1.0),
        highway: byte(1.0),
        ..bare()
    };
    for shed in [0.05, 0.3, 0.6, 1.0] {
        for attr in [-0.99, 0.0, 0.99] {
            let decked = Decked::new((&leafy, shed), (&leafy, 0.0), EVEN, EVEN).sunlit(attr);
            for shade in [-1.0, 0.0, 1.0] {
                for shelter in [0.0, 1.0] {
                    for highway in [0.0, 1.0] {
                        let weights = avoiding(Weights {
                            tree: 1.0,
                            shade,
                            shelter,
                            highway,
                            ..no_pref()
                        });
                        assert!(
                            decked.multiplier(1, &weights) > decked.multiplier(3, &weights),
                            "shed {shed} attr {attr} shade {shade} shelter {shelter} highway {highway}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn an_end_under_scaffolding_still_routes_while_avoiding() {
    let decked = Decked::new((&bare(), 1.0), (&bare(), 1.0), EVEN, EVEN);
    let weights = avoiding(no_pref());
    let result = decked.route(&weights).expect("connected");
    assert!(result.walk_meters.is_finite());
    let network = Network {
        graph: &decked.graph,
        fields: &decked.fields,
    };
    for step in &result.steps {
        let from = if step.forward {
            decked.graph.node_a(step.edge)
        } else {
            decked.graph.node_b(step.edge)
        };
        assert!(
            network
                .eff_seconds(step.edge, &weights, 0.0, from)
                .is_finite()
        );
    }
}

#[test]
fn no_scaffolding_attribute_reaches_one_so_every_floor_stays_positive() {
    let covered = EdgeSpec {
        direct_canopy: byte(1.0),
        ..bare()
    };
    let decked = Decked::new((&covered, 1.0), (&covered, 1.0), EVEN, EVEN).sunlit(127.0 / 128.0);
    let network = Network {
        graph: &decked.graph,
        fields: &decked.fields,
    };
    assert!(
        decked
            .fields
            .sheds
            .as_ref()
            .is_some_and(|sheds| sheds.max_coverage() < 1.0)
    );
    assert!(decked.graph.max_direct_canopy() < 1.0);
    assert!(network.max_shelter() < 1.0);
    for allow_sheds in [true, false] {
        for shade in [-1.0, 1.0] {
            let weights = Weights {
                tree: 1.0,
                landmark: 1.0,
                art: 1.0,
                commercial: 1.0,
                shelter: 1.0,
                shade,
                allow_sheds,
                ..no_pref()
            };
            let floor = network.min_multiplier(&weights);
            assert!(floor > 0.0);
            for edge in 0..decked.graph.edge_count() {
                assert!(network.edge_multiplier(edge, &weights, 0.0) >= floor);
                let from = decked.graph.node_a(edge);
                assert!(
                    network.eff_seconds(edge, &weights, 0.0, from)
                        >= (decked.graph.length(edge) / WALK_METERS_PER_SECOND) * floor - 1e-9
                );
            }
        }
    }
}

#[test]
fn an_oblique_sun_takes_shade_off_a_deck_but_not_shelter_or_the_penalty() {
    let mut decked = Decked::new((&bare(), 1.0), (&bare(), 0.0), EVEN, EVEN).sunlit(0.8);
    let overhead = decked.multiplier(1, &shade(-1.0));
    let sheltered = decked.multiplier(1, &shelter(1.0));
    let avoided = decked.multiplier(1, &avoiding(no_pref()));
    // The sun square across the street, low enough to slide the shadow half the deck's depth.
    if let Some(sheds) = decked.fields.sheds.as_mut() {
        sheds.sun_azimuth.fill(FRAC_PI_2);
        sheds.translate.fill(DEFAULT_DECK_DEPTH_METERS / 2.0);
    }
    let sunlit = quantized(0.8);
    let shaded_share = decked.shed(1) / 2.0;
    close(
        decked.multiplier(1, &shade(-1.0)),
        1.0 + sunlit * (1.0 - 2.0 * shaded_share),
        1e-12,
    );
    assert!(decked.multiplier(1, &shade(-1.0)) > overhead);
    assert_eq!(decked.multiplier(1, &shelter(1.0)), sheltered);
    assert_eq!(decked.multiplier(1, &avoiding(no_pref())), avoided);
}
