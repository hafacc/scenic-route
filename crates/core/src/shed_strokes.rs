//! Scaffolding as a line on the sidewalk it covers, as GeoJSON for the map's sheds source; a port of
//! web/src/tiles/shed-strokes.ts and the strokes half of web/src/tiles/path-strokes.ts.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::chain::{Chain, Step, chain_paths};
use crate::graph::Graph;
use crate::mvt::{project_x, project_y};
use crate::sheds::{ShedHistory, StandingSpan, standing_sheds};

/// A span stops short of its corner because a shed covers its own lot's frontage.
pub const CORNER_REACH_METERS: f64 = 6.0;

const HEAD_ROUND: u8 = 0x1;
const TAIL_ROUND: u8 = 0x2;
const CLOSED: u8 = 0x4;

// A piece's polyline in zoom-0 world pixels, the nodes it may join through and whether each end
// stands on a node.
struct Piece {
    xs: Vec<f64>,
    ys: Vec<f64>,
    head: Option<usize>,
    tail: Option<usize>,
    head_on_node: bool,
    tail_on_node: bool,
}

// One piece per span; two ends of a shed within reach of a node, and no third, are drawn through it.
fn shed_pieces(graph: &Graph, spans: &[StandingSpan]) -> Vec<Piece> {
    let spans: Vec<&StandingSpan> = spans.iter().filter(|span| span.t1 > span.t0).collect();
    let mut facing: HashMap<usize, Vec<(usize, bool)>> = HashMap::new();
    for (index, span) in spans.iter().enumerate() {
        let length = graph.length(span.edge);
        for (node, gap, tail) in [
            (graph.node_a(span.edge), span.t0 * length, false),
            (graph.node_b(span.edge), (1.0 - span.t1) * length, true),
        ] {
            if gap <= CORNER_REACH_METERS {
                facing.entry(node).or_default().push((index, tail));
            }
        }
    }
    let mut joined_head = vec![false; spans.len()];
    let mut joined_tail = vec![false; spans.len()];
    for ends in facing.values() {
        // Two ends of one edge are a span joined to itself, or two spans with uncovered ground between.
        if ends.len() == 2 && spans[ends[0].0].edge != spans[ends[1].0].edge {
            for &(index, tail) in ends {
                if tail {
                    joined_tail[index] = true;
                } else {
                    joined_head[index] = true;
                }
            }
        }
    }
    spans
        .iter()
        .enumerate()
        .map(|(index, span)| {
            let from = if joined_head[index] { 0.0 } else { span.t0 };
            let to = if joined_tail[index] { 1.0 } else { span.t1 };
            let length = graph.length(span.edge);
            let (lngs, lats) = graph.sub_edge_path_as_web(span.edge, from * length, to * length);
            Piece {
                xs: lngs.iter().map(|&lng| project_x(lng, 0)).collect(),
                ys: lats.iter().map(|&lat| project_y(lat, 0)).collect(),
                head: joined_head[index].then(|| graph.node_a(span.edge)),
                tail: joined_tail[index].then(|| graph.node_b(span.edge)),
                head_on_node: from == 0.0,
                tail_on_node: to == 1.0,
            }
        })
        .collect()
}

/// Every shed's line on the day, packed as the web packs them: relative to the first vertex and
/// held to 32-bit floats, which is what the web's GeoJSON is unprojected from.
struct Strokes {
    origin_x: f64,
    origin_y: f64,
    points: Vec<f32>,
    starts: Vec<usize>,
    caps: Vec<u8>,
}

fn pack_strokes(pieces: &[Piece], chains: &[Chain]) -> Strokes {
    let origin_x = pieces.first().map_or(0.0, |piece| piece.xs[0]);
    let origin_y = pieces.first().map_or(0.0, |piece| piece.ys[0]);
    let mut strokes = Strokes {
        origin_x,
        origin_y,
        points: Vec::new(),
        starts: vec![0],
        caps: Vec::new(),
    };
    for Chain { steps, closed } in chains {
        let from = strokes.points.len() / 2;
        for &Step { path, reversed } in steps {
            let piece = &pieces[path];
            // The first vertex of a later piece is the node the one before it ended on.
            let first = if strokes.points.len() / 2 == from {
                0
            } else {
                1
            };
            for step in first..piece.xs.len() {
                let vertex = if reversed {
                    piece.xs.len() - 1 - step
                } else {
                    step
                };
                strokes.points.push((piece.xs[vertex] - origin_x) as f32);
                strokes.points.push((piece.ys[vertex] - origin_y) as f32);
            }
        }
        // The stroke closes a ring itself.
        if *closed && strokes.points.len() / 2 - from > 1 {
            strokes.points.truncate(strokes.points.len() - 2);
        }
        let (head, tail) = (steps[0], steps[steps.len() - 1]);
        let head_on_node = if head.reversed {
            pieces[head.path].tail_on_node
        } else {
            pieces[head.path].head_on_node
        };
        let tail_on_node = if tail.reversed {
            pieces[tail.path].head_on_node
        } else {
            pieces[tail.path].tail_on_node
        };
        strokes.caps.push(if *closed {
            CLOSED
        } else {
            (if head_on_node { HEAD_ROUND } else { 0 })
                | (if tail_on_node { TAIL_ROUND } else { 0 })
        });
        strokes.starts.push(strokes.points.len() / 2);
    }
    strokes
}

// A zoom-0 world pixel as [longitude, latitude], as web/src/tiles/mercator.ts unprojects it.
fn lng_lat(x: f64, y: f64) -> [f64; 2] {
    const EARTH_RADIUS: f64 = 6_378_137.0;
    let transform_scale = 0.5 / (std::f64::consts::PI * EARTH_RADIUS);
    let degrees = 180.0 / std::f64::consts::PI;
    let mercator_x = (x / 256.0 - 0.5) / transform_scale;
    let mercator_y = (y / 256.0 - 0.5) / -transform_scale;
    [
        mercator_x * degrees / EARTH_RADIUS,
        (2.0 * libm::atan(libm::exp(mercator_y / EARTH_RADIUS)) - std::f64::consts::PI / 2.0)
            * degrees,
    ]
}

/// The day's sheds as a GeoJSON FeatureCollection: a line per shed run and a point at each end
/// that stands on a node, which the map rounds off. `None` when no shed stands that day, or the
/// history was placed against another graph.
pub fn shed_strokes_geojson(graph: &Graph, history: &ShedHistory, day: i64) -> Option<Value> {
    let mut pieces: Vec<Piece> = Vec::new();
    let mut chains: Vec<Chain> = Vec::new();
    // Chained a shed at a time, so one shed's line never runs on into its neighbor's.
    for spans in standing_sheds(graph, history, day) {
        let own = shed_pieces(graph, &spans);
        let ends: Vec<_> = own.iter().map(|piece| (piece.head, piece.tail)).collect();
        for chain in chain_paths(&ends) {
            chains.push(Chain {
                steps: chain
                    .steps
                    .iter()
                    .map(|step| Step {
                        path: step.path + pieces.len(),
                        reversed: step.reversed,
                    })
                    .collect(),
                closed: chain.closed,
            });
        }
        pieces.extend(own);
    }
    if chains.is_empty() {
        return None;
    }
    let strokes = pack_strokes(&pieces, &chains);
    let at = |vertex: usize| {
        lng_lat(
            f64::from(strokes.points[vertex * 2]) + strokes.origin_x,
            f64::from(strokes.points[vertex * 2 + 1]) + strokes.origin_y,
        )
    };
    let mut features = Vec::new();
    for (stroke, &caps) in strokes.caps.iter().enumerate() {
        let (from, to) = (strokes.starts[stroke], strokes.starts[stroke + 1]);
        let mut coordinates: Vec<[f64; 2]> = (from..to).map(at).collect();
        if caps & CLOSED != 0
            && let Some(&first) = coordinates.first()
        {
            coordinates.push(first);
        }
        features.push(json!({
            "type": "Feature",
            "properties": {},
            "geometry": { "type": "LineString", "coordinates": coordinates },
        }));
        for (flag, vertex) in [(HEAD_ROUND, from), (TAIL_ROUND, to.wrapping_sub(1))] {
            if caps & flag != 0 {
                features.push(json!({
                    "type": "Feature",
                    "properties": {},
                    "geometry": { "type": "Point", "coordinates": at(vertex) },
                }));
            }
        }
    }
    Some(json!({ "type": "FeatureCollection", "features": features }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unprojects_the_origin_and_a_corner() {
        assert_eq!(lng_lat(128.0, 128.0), [0.0, 0.0]);
        let [lng, lat] = lng_lat(0.0, 0.0);
        assert!((lng + 180.0).abs() < 1e-9);
        assert!((lat - 85.051_128_779_8).abs() < 1e-6);
    }
}
