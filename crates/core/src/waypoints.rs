//! The pins that hand a route to Google Maps' walking router: corners chosen by an exact dynamic
//! program over what each leg's plain walk gives up; a port of web/src/routing/waypoints.ts.

use std::collections::HashSet;

use crate::cost::{Network, Weights, edge_forward};
use crate::graph::{EdgeKind, Graph};
use crate::search::{NodeHeap, RouteStep, step_from, step_seconds};
use crate::walk::{WALK_METERS_PER_SECOND, walk_seconds_per_meter};

/// Google takes 3 waypoints on mobile browsers and 9 elsewhere, silently dropping any extras.
pub const MAX_WAYPOINTS: usize = 9;

/// A pinned point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Waypoint {
    /// Latitude.
    pub lat: f64,
    /// Longitude.
    pub lng: f64,
}

/// The pins for one route and what they give up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WaypointPlan {
    /// The pinned points, in route order.
    pub waypoints: Vec<Waypoint>,
    /// Effective seconds of scenic value the approximation gives up.
    pub lost_seconds: f64,
    /// Corners the choice was made over.
    pub candidate_count: usize,
    /// The route rides a train, so Google gets the ends in transit mode and no pins.
    pub rides: bool,
}

/// Plain Tobler walking; crossings must be freed explicitly, and boats and trains barred.
pub(crate) const PROXY_WEIGHTS: Weights = Weights {
    tree: 0.0,
    ferry: 0.0,
    landmark: 0.0,
    art: 0.0,
    highway: 0.0,
    hill: 0.0,
    commercial: 0.0,
    industrial: 0.0,
    historic: 0.0,
    bridge: 0.0,
    shade: 0.0,
    shelter: 0.0,
    familiar: 0.0,
    pollen: 0.0,
    transit: 0.0,
    allow_ferries: false,
    allow_transit: false,
    allow_sheds: true,
    allow_crossings: true,
};

// Finite so a plan still comes out when the route crosses water the proxy can't.
const UNREACHABLE_LEG_SECONDS: f64 = 1e9;

// Floating slack, so a bound that is exactly the answer still admits it.
const BOUND_SLACK_SECONDS: f64 = 1e-6;

// Google snaps a mid-block pin to either side of the street; a corner snaps where you meant.
fn is_corner(graph: &Graph, node: usize) -> bool {
    !graph.node_mid_roadway(node)
        && graph
            .neighbors(node)
            .any(|edge| graph.kind(edge) == EdgeKind::Crossing)
}

// Bounded by crossings chained through islands, not by distance.
fn junction_nodes(graph: &Graph, node: usize) -> HashSet<usize> {
    let mut junction = HashSet::from([node]);
    let mut frontier = vec![node];
    let mut head = 0;
    while head < frontier.len() {
        let at = frontier[head];
        head += 1;
        for edge in graph.neighbors(at) {
            if graph.kind(edge) == EdgeKind::Crossing {
                let across = graph.other_end(edge, at);
                if junction.insert(across) && graph.node_mid_roadway(across) {
                    frontier.push(across);
                }
            }
        }
    }
    junction
}

// Direction is part of the identity, since a climb one way is a descent the other.
fn directed_edge(edge: usize, forward: bool) -> usize {
    edge * 2 + usize::from(forward)
}

struct RouteWalk {
    nodes: Vec<usize>,
    // Cumulative reader-weighted cost from nodes[0].
    value_cost: Vec<f64>,
    // Cumulative proxy cost, which bounds each search's radius.
    proxy_cost: Vec<f64>,
    // Raw seconds since departure at each node, for the sun.
    elapsed: Vec<f64>,
}

fn walk_route(network: &Network, steps: &[RouteStep], weights: &Weights) -> RouteWalk {
    let graph = network.graph;
    let mut walk = RouteWalk {
        nodes: Vec::new(),
        value_cost: vec![0.0],
        proxy_cost: vec![0.0],
        elapsed: Vec::new(),
    };
    // The end partials run between no two nodes, so no pin carves them, but the clock still runs.
    let mut elapsed = 0.0;
    for (index, step) in steps.iter().enumerate() {
        let from = step_from(graph, step);
        let last = index == steps.len() - 1;
        if index > 0 && !last {
            let value = walk.value_cost[walk.value_cost.len() - 1]
                + network.eff_seconds(step.edge, weights, elapsed, from);
            walk.value_cost.push(value);
            // Only ever read as a search radius, so pricing a ferry as a flat walk keeps it bounded.
            let proxy = walk.proxy_cost[walk.proxy_cost.len() - 1]
                + if step.kind == EdgeKind::Ferry {
                    graph.length(step.edge) / WALK_METERS_PER_SECOND
                } else {
                    network.eff_seconds(step.edge, &PROXY_WEIGHTS, elapsed, from)
                };
            walk.proxy_cost.push(proxy);
        }
        let seconds = step_seconds(network, step, elapsed);
        if !last {
            walk.nodes.push(graph.other_end(step.edge, from));
            walk.elapsed.push(elapsed + seconds);
        }
        elapsed += seconds;
    }
    walk
}

// One search per anchor fills a whole cost row; arrays are cleared only where written.
struct ProxyExplorer<'a> {
    network: &'a Network<'a>,
    weights: &'a Weights,
    route_edges: HashSet<usize>,
    distance: Vec<f64>,
    value_cost: Vec<f64>,
    elapsed: Vec<f64>,
    settled: Vec<bool>,
    touched: Vec<usize>,
    heap: NodeHeap,
}

impl<'a> ProxyExplorer<'a> {
    fn new(network: &'a Network<'a>, weights: &'a Weights, route_edges: HashSet<usize>) -> Self {
        let node_count = network.graph.node_count();
        Self {
            network,
            weights,
            route_edges,
            distance: vec![f64::INFINITY; node_count],
            value_cost: vec![0.0; node_count],
            elapsed: vec![0.0; node_count],
            settled: vec![false; node_count],
            touched: Vec::new(),
            heap: NodeHeap::new(),
        }
    }

    // The bound is what the route itself achieves, so it never cuts off a useful target.
    fn run(&mut self, source: usize, elapsed_at_source: f64, targets: &[usize], bound: f64) {
        for &node in &self.touched {
            self.distance[node] = f64::INFINITY;
            self.settled[node] = false;
        }
        self.touched.clear();
        self.heap.clear();

        let mut pending: HashSet<usize> = targets.iter().copied().collect();
        self.distance[source] = 0.0;
        self.value_cost[source] = 0.0;
        self.elapsed[source] = elapsed_at_source;
        self.touched.push(source);
        self.heap.push(0.0, source);

        let graph = self.network.graph;
        let limit = bound + BOUND_SLACK_SECONDS;
        while !self.heap.is_empty() && !pending.is_empty() {
            if self.heap.peek_key() > limit {
                break;
            }
            let node = self.heap.pop();
            if self.settled[node] {
                continue; // a stale duplicate left by lazy deletion
            }
            self.settled[node] = true;
            pending.remove(&node);
            for edge in graph.neighbors(node) {
                let kind = graph.kind(edge);
                if kind == EdgeKind::Ferry || kind.is_transit() {
                    continue; // the proxy walks; it cannot put anyone on a boat or a train
                }
                let neighbor = graph.other_end(edge, node);
                let forward = edge_forward(graph, edge, node);
                let walked = graph.length(edge) * walk_seconds_per_meter(graph, edge, forward);
                let relaxed = self.distance[node] + walked;
                if relaxed < self.distance[neighbor] {
                    if self.distance[neighbor] == f64::INFINITY {
                        self.touched.push(neighbor);
                    }
                    self.distance[neighbor] = relaxed;
                    self.record(neighbor, node, edge, walked);
                    self.heap.push(relaxed, neighbor);
                } else if relaxed == self.distance[neighbor]
                    && self.route_edges.contains(&directed_edge(edge, forward))
                {
                    // Ties go to the route's own walk; only the recorded price moves, so the heap entry still holds.
                    self.record(neighbor, node, edge, walked);
                }
            }
        }
    }

    fn record(&mut self, neighbor: usize, node: usize, edge: usize, walked: f64) {
        self.value_cost[neighbor] = self.value_cost[node]
            + self
                .network
                .eff_seconds(edge, self.weights, self.elapsed[node], node);
        self.elapsed[neighbor] =
            self.elapsed[node] + walked + self.network.crossing_wait(edge, node);
    }

    // None when the last search never reached `node`.
    fn cost_to(&self, node: usize) -> Option<f64> {
        self.settled[node].then(|| self.value_cost[node])
    }
}

/// The pins for a route, exactly optimal over its corners given a plain-walking proxy for Google.
pub(crate) fn plan_waypoints(
    network: &Network,
    steps: &[RouteStep],
    weights: &Weights,
    limit: usize,
) -> WaypointPlan {
    // A walking router would walk between the stations, so a route that rides is handed over whole.
    if steps.iter().any(|step| step.kind == EdgeKind::Ride) {
        return WaypointPlan {
            rides: true,
            ..WaypointPlan::default()
        };
    }
    let graph = network.graph;
    let walk = walk_route(network, steps, weights);
    if walk.nodes.len() <= 1 {
        // The ends are snaps part way along an edge, which no pin can carve and no leg can join.
        return WaypointPlan::default();
    }
    let last_index = walk.nodes.len() - 1;
    // Revisited nodes are skipped: a backward leg can't be expressed in the DAG and would wedge the tab.
    let mut anchors = vec![0];
    let mut visited = HashSet::from([walk.nodes[0]]);
    // Seeded with the start's intersection, where anchor 0 already stands.
    let mut junction = junction_nodes(graph, walk.nodes[0]);
    for (index, &node) in walk.nodes.iter().enumerate().take(last_index).skip(1) {
        if !visited.contains(&node) && !junction.contains(&node) && is_corner(graph, node) {
            anchors.push(index);
            junction = junction_nodes(graph, node);
        }
        visited.insert(node);
    }
    anchors.push(last_index);

    let count = anchors.len();
    // What pinning a then b gives up: the proxy's a..b walk at the reader's weights, less the route's own.
    let mut cost = vec![UNREACHABLE_LEG_SECONDS; count * count];
    let route_edges = steps
        .iter()
        .map(|step| directed_edge(step.edge, step.forward))
        .collect();
    let mut explorer = ProxyExplorer::new(network, weights, route_edges);
    for from in 0..count - 1 {
        let from_index = anchors[from];
        let ahead: Vec<usize> = anchors[from + 1..]
            .iter()
            .map(|&index| walk.nodes[index])
            .collect();
        explorer.run(
            walk.nodes[from_index],
            walk.elapsed[from_index],
            &ahead,
            walk.proxy_cost[last_index] - walk.proxy_cost[from_index],
        );
        for to in from + 1..count {
            let to_index = anchors[to];
            if let Some(reached) = explorer.cost_to(walk.nodes[to_index]) {
                cost[from * count + to] =
                    reached - (walk.value_cost[to_index] - walk.value_cost[from_index]);
            }
        }
    }

    if count == 2 {
        return WaypointPlan {
            lost_seconds: cost[count - 1],
            ..WaypointPlan::default()
        };
    }
    // Legs run to one more than the pins allowed, since the last leg lands on the destination.
    let max_legs = limit.min(count - 2) + 1;
    let mut best = vec![f64::INFINITY; (max_legs + 1) * count];
    let mut previous = vec![usize::MAX; (max_legs + 1) * count];
    best[0] = 0.0;
    for legs in 1..=max_legs {
        for to in legs..count {
            for from in legs - 1..to {
                let total = best[(legs - 1) * count + from] + cost[from * count + to];
                if total < best[legs * count + to] {
                    best[legs * count + to] = total;
                    previous[legs * count + to] = from;
                }
            }
        }
    }

    let mut best_legs = 1;
    for legs in 2..=max_legs {
        if best[legs * count + count - 1] < best[best_legs * count + count - 1] {
            best_legs = legs;
        }
    }

    let mut pins = Vec::new();
    let mut at = count - 1;
    for legs in (2..=best_legs).rev() {
        at = previous[legs * count + at];
        pins.push(anchors[at]);
    }
    pins.reverse();
    WaypointPlan {
        waypoints: pins
            .into_iter()
            .map(|index| Waypoint {
                lat: graph.node_lat(walk.nodes[index]),
                lng: graph.node_lng(walk.nodes[index]),
            })
            .collect(),
        lost_seconds: best[best_legs * count + count - 1],
        candidate_count: count - 2,
        rides: false,
    }
}
