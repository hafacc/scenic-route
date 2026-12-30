//! Snapping a point onto the walking network; a port of web/src/routing/snap.ts.

use std::collections::{HashMap, HashSet};

use crate::graph::{EdgeKind, Graph};
use crate::js::js_round;

/// How far a query point may sit from the network.
pub const SNAP_RADIUS_METERS: f64 = 300.0;
const METERS_PER_DEGREE_LAT: f64 = 111_320.0;
const TARGET_CELL_METERS: f64 = 250.0;
const EARTH_RADIUS_METERS: f64 = 6_371_000.0;
// Cell coordinates never reach this, so packed keys never collide.
const CELL_KEY_STRIDE: i64 = 1 << 20;

/// A latitude and longitude in degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LatLng {
    /// Degrees north.
    pub lat: f64,
    /// Degrees east.
    pub lng: f64,
}

/// A point placed on an edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snap {
    /// The edge it lies on.
    pub edge: usize,
    /// Meters along the edge's polyline from node a, scaled to its geodesic length.
    pub meters_from_a: f64,
    /// The projected point on the edge.
    pub point: LatLng,
    /// From the query point to the projected point.
    pub distance_meters: f64,
    /// The connected component of the edge's node a.
    pub component: u16,
}

/// Why two points could not be snapped into one component.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapFailure {
    /// No walking edge near the start.
    StartTooFar,
    /// No walking edge near the destination.
    DestTooFar,
    /// The two ends lie in no shared component.
    Disconnected,
}

/// Great-circle meters between two points.
pub fn haversine_meters(a_lat: f64, a_lng: f64, b_lat: f64, b_lng: f64) -> f64 {
    let to_rad = std::f64::consts::PI / 180.0;
    let lat1 = a_lat * to_rad;
    let lat2 = b_lat * to_rad;
    let delta_lat = (b_lat - a_lat) * to_rad;
    let delta_lng = (b_lng - a_lng) * to_rad;
    let sin_lat = libm::sin(delta_lat / 2.0);
    let sin_lng = libm::sin(delta_lng / 2.0);
    let inner = sin_lat * sin_lat + libm::cos(lat1) * libm::cos(lat2) * sin_lng * sin_lng;
    2.0 * EARTH_RADIUS_METERS * libm::asin(inner.sqrt().min(1.0))
}

fn cell_key(cell_x: i64, cell_y: i64) -> i64 {
    cell_x * CELL_KEY_STRIDE + cell_y
}

/// A grid over the walking edges' bounding boxes.
pub struct SnapIndex {
    cell_units_x: f64,
    cell_units_y: f64,
    cell_meters: f64,
    cells: HashMap<i64, Vec<u32>>,
}

impl SnapIndex {
    /// Indexes every walking edge; crossings, links, ferries and transit are never snapped onto.
    pub fn build(graph: &Graph) -> Self {
        let (_, origin_lat, scale) = graph.quantization();
        let meters_per_unit_lat = scale * METERS_PER_DEGREE_LAT;
        let reference_lat = (origin_lat + 0.25) * (std::f64::consts::PI / 180.0);
        let meters_per_unit_lng = meters_per_unit_lat * libm::cos(reference_lat);
        let cell_units_x = js_round(TARGET_CELL_METERS / meters_per_unit_lng).max(1.0);
        let cell_units_y = js_round(TARGET_CELL_METERS / meters_per_unit_lat).max(1.0);
        let cell_meters =
            (cell_units_x * meters_per_unit_lng).min(cell_units_y * meters_per_unit_lat);

        let mut cells: HashMap<i64, Vec<u32>> = HashMap::new();
        for edge in 0..graph.edge_count() {
            let kind = graph.kind(edge);
            if matches!(kind, EdgeKind::Crossing | EdgeKind::Link | EdgeKind::Ferry)
                || kind.is_transit()
            {
                continue;
            }
            let mut bounds: Option<(i64, i64, i64, i64)> = None;
            graph.for_each_quantized(edge, |x, y| {
                bounds = Some(match bounds {
                    None => (x, x, y, y),
                    Some((min_x, max_x, min_y, max_y)) => {
                        (min_x.min(x), max_x.max(x), min_y.min(y), max_y.max(y))
                    }
                });
            });
            let Some((min_x, max_x, min_y, max_y)) = bounds else {
                continue;
            };
            let from_x = (min_x as f64 / cell_units_x).floor() as i64;
            let to_x = (max_x as f64 / cell_units_x).floor() as i64;
            let from_y = (min_y as f64 / cell_units_y).floor() as i64;
            let to_y = (max_y as f64 / cell_units_y).floor() as i64;
            for cell_x in from_x..=to_x {
                for cell_y in from_y..=to_y {
                    cells
                        .entry(cell_key(cell_x, cell_y))
                        .or_default()
                        .push(edge as u32);
                }
            }
        }
        Self {
            cell_units_x,
            cell_units_y,
            cell_meters,
            cells,
        }
    }

    fn center_cell(&self, graph: &Graph, point: LatLng) -> (i64, i64) {
        let (origin_lng, origin_lat, scale) = graph.quantization();
        let quantized_x = js_round((point.lng - origin_lng) / scale);
        let quantized_y = js_round((point.lat - origin_lat) / scale);
        (
            (quantized_x / self.cell_units_x).floor() as i64,
            (quantized_y / self.cell_units_y).floor() as i64,
        )
    }

    /// The nearest edge per component within the snap radius, searched in expanding rings.
    pub fn candidates(&self, graph: &Graph, point: LatLng) -> Vec<Snap> {
        let (center_x, center_y) = self.center_cell(graph, point);
        let max_ring = (SNAP_RADIUS_METERS / self.cell_meters).ceil() as i64 + 1;
        // In first-seen order, as the TS's Map iterates.
        let mut best: Vec<Snap> = Vec::new();
        let mut visited: HashSet<u32> = HashSet::new();
        for ring in 0..=max_ring {
            for cell_x in center_x - ring..=center_x + ring {
                for cell_y in center_y - ring..=center_y + ring {
                    if (cell_x - center_x).abs() != ring && (cell_y - center_y).abs() != ring {
                        continue;
                    }
                    let Some(edges) = self.cells.get(&cell_key(cell_x, cell_y)) else {
                        continue;
                    };
                    for &edge in edges {
                        if !visited.insert(edge) {
                            continue;
                        }
                        let edge = edge as usize;
                        let (meters_from_a, projected, distance_meters) =
                            project_to_edge(graph, edge, point);
                        if distance_meters > SNAP_RADIUS_METERS {
                            continue;
                        }
                        // Each sidewalk has its own offset geometry, so the nearest edge is the nearer side.
                        let component = graph.node_component(graph.node_a(edge));
                        let snap = Snap {
                            edge,
                            meters_from_a,
                            point: projected,
                            distance_meters,
                            component,
                        };
                        match best
                            .iter_mut()
                            .find(|incumbent| incumbent.component == component)
                        {
                            Some(incumbent) if distance_meters < incumbent.distance_meters => {
                                *incumbent = snap
                            }
                            Some(_) => {}
                            None => best.push(snap),
                        }
                    }
                }
            }
        }
        best
    }

    /// The nearest indexed edge within `max_meters` of `point`, in any component: (edge, meters
    /// away, meters from a). The block of cells searched grows with `max_meters`; on a tie the
    /// edge met first wins, as on the web.
    pub fn nearest_edge(
        &self,
        graph: &Graph,
        point: LatLng,
        max_meters: f64,
    ) -> Option<(usize, f64, f64)> {
        let (center_x, center_y) = self.center_cell(graph, point);
        let ring = (max_meters / self.cell_meters).ceil() as i64;
        let mut best: Option<(usize, f64, f64)> = None;
        let mut visited: HashSet<u32> = HashSet::new();
        for cell_x in center_x - ring..=center_x + ring {
            for cell_y in center_y - ring..=center_y + ring {
                let Some(edges) = self.cells.get(&cell_key(cell_x, cell_y)) else {
                    continue;
                };
                for &edge in edges {
                    if !visited.insert(edge) {
                        continue;
                    }
                    let edge = edge as usize;
                    let (meters_from_a, _, distance_meters) = project_to_edge(graph, edge, point);
                    if distance_meters <= max_meters
                        && best.is_none_or(|(_, nearest, _)| distance_meters < nearest)
                    {
                        best = Some((edge, distance_meters, meters_from_a));
                    }
                }
            }
        }
        best
    }

    /// Both ends snapped into the component that puts them nearest the query points.
    pub fn snap_pair(
        &self,
        graph: &Graph,
        start: LatLng,
        dest: LatLng,
    ) -> Result<(Snap, Snap), SnapFailure> {
        let starts = self.candidates(graph, start);
        if starts.is_empty() {
            return Err(SnapFailure::StartTooFar);
        }
        let dests = self.candidates(graph, dest);
        if dests.is_empty() {
            return Err(SnapFailure::DestTooFar);
        }
        let mut best: Option<(Snap, Snap)> = None;
        let mut best_total = f64::INFINITY;
        for start in &starts {
            let Some(dest) = dests.iter().find(|dest| dest.component == start.component) else {
                continue;
            };
            let total = start.distance_meters + dest.distance_meters;
            if total < best_total {
                best_total = total;
                best = Some((*start, *dest));
            }
        }
        best.ok_or(SnapFailure::Disconnected)
    }
}

/// The nearest point on an edge: (meters from a, the point, meters away).
pub fn project_to_edge(graph: &Graph, edge: usize, point: LatLng) -> (f64, LatLng, f64) {
    let (lngs, lats) = graph.edge_path(edge);
    if lngs.is_empty() {
        return (0.0, point, f64::INFINITY);
    }
    let cos_lat = libm::cos(point.lat * (std::f64::consts::PI / 180.0));
    let local_x = |vertex_lng: f64| (vertex_lng - point.lng) * METERS_PER_DEGREE_LAT * cos_lat;
    let local_y = |vertex_lat: f64| (vertex_lat - point.lat) * METERS_PER_DEGREE_LAT;

    let mut best_distance2 = f64::INFINITY;
    let mut best_segment = 0;
    let mut best_param = 0.0;
    let mut best_along_raw = 0.0;
    let mut along_raw = 0.0;
    let mut previous_x = local_x(lngs[0]);
    let mut previous_y = local_y(lats[0]);
    for segment in 0..lngs.len().saturating_sub(1) {
        let next_x = local_x(lngs[segment + 1]);
        let next_y = local_y(lats[segment + 1]);
        let delta_x = next_x - previous_x;
        let delta_y = next_y - previous_y;
        let segment_length2 = delta_x * delta_x + delta_y * delta_y;
        let param = if segment_length2 > 0.0 {
            ((-previous_x * delta_x + -previous_y * delta_y) / segment_length2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let projected_x = previous_x + param * delta_x;
        let projected_y = previous_y + param * delta_y;
        let distance2 = projected_x * projected_x + projected_y * projected_y;
        if distance2 < best_distance2 {
            best_distance2 = distance2;
            best_segment = segment;
            best_param = param;
            best_along_raw = along_raw + param * segment_length2.sqrt();
        }
        along_raw += segment_length2.sqrt();
        previous_x = next_x;
        previous_y = next_y;
    }

    let scale = if along_raw > 0.0 {
        graph.length(edge) / along_raw
    } else {
        0.0
    };
    let next = (best_segment + 1).min(lngs.len() - 1);
    let projected = LatLng {
        lat: lats[best_segment] + best_param * (lats[next] - lats[best_segment]),
        lng: lngs[best_segment] + best_param * (lngs[next] - lngs[best_segment]),
    };
    (best_along_raw * scale, projected, best_distance2.sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn haversine_of_a_degree_of_latitude() {
        let meters = haversine_meters(40.0, -74.0, 41.0, -74.0);
        assert!((meters - 111_194.9).abs() < 1.0);
    }
}
