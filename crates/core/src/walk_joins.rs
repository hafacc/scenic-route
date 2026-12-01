//! The walked streets with their gaps at intersections closed, for drawing only: crossings carry no
//! id of their own, so no walk is ever recorded on one. Nothing routed or remembered reads this.
//! A port of web/src/walks/joins.ts.

use std::collections::{HashMap, HashSet};

use crate::graph::{EdgeKind, Graph};

/// The most a gap may be, in meters: 98% or more of the ways over an intersection in each region.
const MAX_JOIN_METERS: f64 = 40.0;
/// A piece of sidewalk or path this short is a corner, not a block, so a gap may run over it.
const CORNER_METERS: f64 = 10.0;
// A gap already bridged by a way this much longer is left alone, or every diagonal would fill a square.
const DETOUR: f64 = 1.5;

struct Join {
    from: usize,
    to: usize,
    meters: f64,
    edges: Vec<usize>,
}

// Every way from `from` over edges `open` allows, nearest first, to each node `stop` ends one at.
fn ways_out(
    graph: &Graph,
    from: usize,
    reach: f64,
    open: impl Fn(usize) -> bool,
    stop: impl Fn(usize) -> bool,
) -> Vec<Join> {
    let mut meters = HashMap::from([(from, 0.0)]);
    let mut via: HashMap<usize, usize> = HashMap::new();
    let mut settled = HashSet::new();
    let mut ways = Vec::new();
    while let Some((nearest, node)) = meters
        .iter()
        .filter(|(node, _)| !settled.contains(*node))
        .map(|(&node, &distance)| (distance, node))
        .min_by(|one: &(f64, usize), other| one.0.total_cmp(&other.0).then(one.1.cmp(&other.1)))
    {
        settled.insert(node);
        if node != from && stop(node) {
            let mut edges = Vec::new();
            let mut at = node;
            while at != from {
                let edge = via[&at];
                edges.push(edge);
                at = graph.other_end(edge, at);
            }
            ways.push(Join {
                from,
                to: node,
                meters: nearest,
                edges,
            });
            continue;
        }
        for edge in graph.neighbors(node) {
            let next = graph.other_end(edge, node);
            let distance = nearest + graph.length(edge);
            if open(edge)
                && distance <= reach
                && meters.get(&next).is_none_or(|&known| distance < known)
            {
                meters.insert(next, distance);
                via.insert(next, edge);
            }
        }
    }
    ways
}

/// The strength of every edge to draw: `strengths` as walked, and the short unrecorded pieces
/// between two walked streets that meet at one intersection at the weaker of the two.
///
/// A gap opens where a walked street stops, and closes at the walked streets nearest to it over
/// crossings, links and corners alone, so a block nobody walked, or a crossing with nothing walked
/// on its far side, is never drawn.
pub fn join_walks(graph: &Graph, strengths: &[u8]) -> Vec<u8> {
    let mut joined = strengths.to_vec();
    let mut ends = vec![0_u8; graph.node_count()];
    let mut strongest = vec![0_u8; graph.node_count()];
    for (edge, &strength) in strengths.iter().enumerate() {
        if strength > 0 {
            for node in [graph.node_a(edge), graph.node_b(edge)] {
                ends[node] = (ends[node] + 1).min(2);
                strongest[node] = strongest[node].max(strength);
            }
        }
    }
    let short = |edge: usize| {
        strengths[edge] == 0
            && match graph.kind(edge) {
                EdgeKind::Crossing | EdgeKind::Link => true,
                EdgeKind::Sidewalk | EdgeKind::Path => graph.length(edge) <= CORNER_METERS,
                _ => false,
            }
    };
    let mut joins = Vec::new();
    for node in (0..graph.node_count()).filter(|&node| ends[node] == 1) {
        let ways = ways_out(graph, node, MAX_JOIN_METERS, short, |reached| {
            ends[reached] > 0
        });
        // Two loose ends find each other; one of the two is enough.
        joins.extend(
            ways.into_iter()
                .filter(|way| ends[way.to] != 1 || way.to > node),
        );
    }
    joins.sort_by(|one, other| {
        one.meters
            .total_cmp(&other.meters)
            .then(one.from.cmp(&other.from))
            .then(one.to.cmp(&other.to))
    });
    for Join {
        from,
        to,
        meters,
        edges,
    } in joins
    {
        let around = ways_out(
            graph,
            from,
            meters * DETOUR,
            |edge| joined[edge] > 0,
            |reached| reached == to,
        );
        if around.is_empty() {
            let strength = strongest[from].min(strongest[to]);
            for edge in edges {
                joined[edge] = joined[edge].max(strength);
            }
        }
    }
    joined
}
