//! Fills a stretch with the location watch off: the streets every plausible walk between its two
//! fixes crossed. A port of web/src/walks/gap.ts.

use std::collections::{HashMap, HashSet};

use crate::graph::{EdgeKind, Graph, NO_SOURCE_ID};
use crate::search::NodeHeap;
use crate::snap::{SnapIndex, haversine_meters};
use crate::walk::WALK_METERS_PER_SECOND;
use crate::walk_tracker::{MATCH_METERS, MAX_WALK_METERS_PER_SECOND, WalkFix};

/// A watch on the move reports every second or so, so a longer silence means it was off.
pub const FILL_AFTER_MS: f64 = 10_000.0;
/// Walkers keep close to the shortest way; a walk this much longer is not one they took.
pub const PLAUSIBLE_DETOUR: f64 = 1.25;
// Either fix can sit up to MATCH_METERS off its street, so the shortest walk is that unsure at
// each end.
const SNAP_SLACK_METERS: f64 = 2.0 * MATCH_METERS;
/// Past this the plausible walks spread over a neighborhood, which says little and costs a big
/// search.
pub const MAX_GAP_MS: f64 = 10.0 * 60.0 * 1000.0;
/// Slower than this the gap held a stop or a wander, which no near-direct walk stands for.
pub const MIN_GAP_METERS_PER_SECOND: f64 = WALK_METERS_PER_SECOND / 2.0;

// A point on an edge, as the meters to each of its ends.
#[derive(Clone, Copy)]
struct End {
    edge: usize,
    to_a: f64,
    to_b: f64,
}

struct Walk {
    meters: f64,
    // From the far end back: the finish's edge first, the start's last.
    edges: Vec<usize>,
}

/// The gap filler: remembers the last fix sharp enough to place.
#[derive(Clone, Debug, Default)]
pub struct WalkGaps {
    last: Option<WalkFix>,
}

impl WalkGaps {
    /// Durable keys to count for the gap before this fix; empty when there was none or nothing is
    /// certain.
    pub fn observe(&mut self, fix: &WalkFix, graph: &Graph, index: &SnapIndex) -> Vec<u64> {
        if !fix.sharp() {
            return Vec::new();
        }
        match self.last.replace(*fix) {
            Some(previous) => crossed(graph, index, &previous, fix),
            None => Vec::new(),
        }
    }
}

/// The streets on the shortest walk whose loss pushes every other walk past the plausible bound.
pub fn crossed(graph: &Graph, index: &SnapIndex, from: &WalkFix, to: &WalkFix) -> Vec<u64> {
    let seconds = (to.at - from.at) / 1000.0;
    let reach = seconds * MAX_WALK_METERS_PER_SECOND;
    let straight = haversine_meters(from.lat, from.lng, to.lat, to.lng);
    if to.at - from.at < FILL_AFTER_MS
        || to.at - from.at > MAX_GAP_MS
        || to
            .speed
            .is_some_and(|speed| speed > MAX_WALK_METERS_PER_SECOND)
        || straight > reach
    {
        return Vec::new();
    }
    let (Some(start), Some(finish)) = (end_of(graph, index, from), end_of(graph, index, to)) else {
        return Vec::new();
    };
    if start.edge == finish.edge {
        return Vec::new();
    }
    let Some(shortest) = walk(graph, start, finish, reach, &|_| 0.0, &HashSet::new()) else {
        return Vec::new();
    };
    if shortest.meters / seconds < MIN_GAP_METERS_PER_SECOND {
        return Vec::new();
    }
    let bound = reach.min(shortest.meters * PLAUSIBLE_DETOUR + SNAP_SLACK_METERS);
    let to_finish = distances(graph, finish, bound);
    let (streets, street_of) = streets_of(graph, &shortest.edges);
    let ends = [start.edge, finish.edge];
    let mut tried: HashSet<usize> = HashSet::new();
    let mut ambiguous: HashSet<usize> = HashSet::new();
    let mut keys = Vec::new();
    for (at, &edge) in shortest.edges.iter().enumerate() {
        let street = street_of[at];
        let sides = &streets[street];
        if graph.durable_key(edge).is_none()
            || sides.iter().any(|side| ends.contains(side))
            || tried.contains(&street)
            || ambiguous.contains(&street)
        {
            continue;
        }
        tried.insert(street);
        let banned: HashSet<usize> = sides.iter().copied().collect();
        let to_goal = |node: usize| to_finish.get(&node).copied().unwrap_or(f64::INFINITY);
        match walk(graph, start, finish, bound, &to_goal, &banned) {
            None => keys.extend(sides.iter().filter_map(|&side| graph.durable_key(side))),
            Some(detour) => {
                // Every street the detour also skips is just as avoidable.
                let kept: HashSet<usize> = detour.edges.iter().copied().collect();
                for (skipped, sides) in streets.iter().enumerate() {
                    if !sides.iter().any(|side| kept.contains(side)) {
                        ambiguous.insert(skipped);
                    }
                }
            }
        }
    }
    keys
}

// A sidewalk stands for its whole street: every side offset from the same source record shares
// it. The streets, then each path edge's street; any other edge is a street of its own.
fn streets_of(graph: &Graph, edges: &[usize]) -> (Vec<Vec<usize>>, Vec<usize>) {
    let mut sides: HashMap<u32, usize> = HashMap::new();
    let mut streets: Vec<Vec<usize>> = Vec::new();
    for &edge in edges {
        let source = graph.source_id(edge);
        if graph.kind(edge) == EdgeKind::Sidewalk && source != NO_SOURCE_ID {
            sides.entry(source).or_insert_with(|| {
                streets.push(Vec::new());
                streets.len() - 1
            });
        }
    }
    if !sides.is_empty() {
        for edge in 0..graph.edge_count() {
            if graph.kind(edge) == EdgeKind::Sidewalk
                && let Some(&street) = sides.get(&graph.source_id(edge))
            {
                streets[street].push(edge);
            }
        }
    }
    let street_of = edges
        .iter()
        .map(|&edge| {
            let source = graph.source_id(edge);
            match sides.get(&source) {
                Some(&street) if graph.kind(edge) == EdgeKind::Sidewalk => street,
                _ => {
                    streets.push(vec![edge]);
                    streets.len() - 1
                }
            }
        })
        .collect();
    (streets, street_of)
}

fn end_of(graph: &Graph, index: &SnapIndex, fix: &WalkFix) -> Option<End> {
    let (edge, _, meters_from_a) = index.nearest_edge(graph, fix.point(), MATCH_METERS)?;
    Some(End {
        edge,
        to_a: meters_from_a,
        to_b: graph.length(edge) - meters_from_a,
    })
}

// On foot only: a ferry or a train leg is a ride, not a street walked.
fn walkable(graph: &Graph, edge: usize) -> bool {
    let kind = graph.kind(edge);
    kind != EdgeKind::Ferry && !kind.is_transit()
}

// A* toward `to` under `bound`, never along `banned`; `to_goal` must not overestimate.
fn walk(
    graph: &Graph,
    from: End,
    to: End,
    bound: f64,
    to_goal: &dyn Fn(usize) -> f64,
    banned: &HashSet<usize>,
) -> Option<Walk> {
    let goal = graph.node_count();
    let (to_a, to_b) = (graph.node_a(to.edge), graph.node_b(to.edge));
    let grown = grow(
        graph,
        from,
        bound,
        to_goal,
        banned,
        &mut |node, g, offer| {
            if node == to_a {
                offer(goal, g + to.to_a, to.edge, 0.0);
            }
            if node == to_b {
                offer(goal, g + to.to_b, to.edge, 0.0);
            }
            node == goal
        },
    );
    let meters = *grown.meters.get(&goal)?;
    let mut edges = Vec::new();
    let mut node = Some(goal);
    while let Some(at) = node {
        edges.push(grown.via[&at]);
        node = grown.back[&at];
    }
    Some(Walk { meters, edges })
}

// Meters from `from` to every node within `bound`; the graph is undirected, so also to `from`.
fn distances(graph: &Graph, from: End, bound: f64) -> HashMap<usize, f64> {
    grow(
        graph,
        from,
        bound,
        &|_| 0.0,
        &HashSet::new(),
        &mut |_, _, _| false,
    )
    .meters
}

struct Grown {
    meters: HashMap<usize, f64>,
    via: HashMap<usize, usize>,
    back: HashMap<usize, Option<usize>>,
}

type Offer<'a> = dyn FnMut(usize, f64, usize, f64) + 'a;

// Best-first from both ends of `from`'s edge; `settle` may offer extra nodes and ends the search
// by returning true.
fn grow(
    graph: &Graph,
    from: End,
    bound: f64,
    to_goal: &dyn Fn(usize) -> f64,
    banned: &HashSet<usize>,
    settle: &mut dyn FnMut(usize, f64, &mut Offer<'_>) -> bool,
) -> Grown {
    let mut grown = Grown {
        meters: HashMap::new(),
        via: HashMap::new(),
        back: HashMap::new(),
    };
    let mut done: HashSet<usize> = HashSet::new();
    let mut heap = NodeHeap::new();
    let mut current: Option<usize> = None;
    let offer = |grown: &mut Grown,
                 heap: &mut NodeHeap,
                 current: Option<usize>,
                 node: usize,
                 g: f64,
                 edge: usize,
                 h: f64| {
        if g + h <= bound && g < grown.meters.get(&node).copied().unwrap_or(f64::INFINITY) {
            grown.meters.insert(node, g);
            grown.via.insert(node, edge);
            grown.back.insert(node, current);
            heap.push(g + h, node);
        }
    };
    let (from_a, from_b) = (graph.node_a(from.edge), graph.node_b(from.edge));
    offer(
        &mut grown,
        &mut heap,
        current,
        from_a,
        from.to_a,
        from.edge,
        to_goal(from_a),
    );
    offer(
        &mut grown,
        &mut heap,
        current,
        from_b,
        from.to_b,
        from.edge,
        to_goal(from_b),
    );
    while !heap.is_empty() {
        let node = heap.pop();
        if !done.insert(node) {
            continue;
        }
        current = Some(node);
        let g = grown.meters.get(&node).copied().unwrap_or(0.0);
        let finished = settle(node, g, &mut |next, g, edge, h| {
            offer(&mut grown, &mut heap, current, next, g, edge, h);
        });
        if finished {
            break;
        }
        for edge in graph.neighbors(node) {
            if !banned.contains(&edge) && walkable(graph, edge) {
                let next = graph.other_end(edge, node);
                offer(
                    &mut grown,
                    &mut heap,
                    current,
                    next,
                    g + graph.length(edge),
                    edge,
                    to_goal(next),
                );
            }
        }
    }
    grown
}
