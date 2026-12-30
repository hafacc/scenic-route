//! Landmarks and art the directions say a route passes; a port of `web/src/routing/pois.ts`. Reads
//! the LMRK/ARTW point blobs the map overlay draws, keeping only what the directions need. Like the
//! directions, it keeps the platform's math rather than `libm`'s, matching the web's TypeScript.

use crate::bytes::Reader;
use crate::error::DecodeError;
use crate::graph::{EdgeKind, Graph, zigzag_varint};
use crate::search::RouteResult;
use crate::snap::LatLng;

const METERS_PER_DEGREE_LAT: f64 = 111_320.0;

/// Which set a point of interest comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PoiKind {
    /// A designated landmark.
    Landmark,
    /// A piece of public art.
    Art,
}

impl PoiKind {
    /// The kind's word: "landmark" or "art".
    pub fn word(self) -> &'static str {
        match self {
            Self::Landmark => "landmark",
            Self::Art => "art",
        }
    }

    /// The four-byte tag its point blob starts with.
    pub fn magic(self) -> &'static str {
        match self {
            Self::Landmark => "LMRK",
            Self::Art => "ARTW",
        }
    }
}

/// A decoded point blob: one position and label per point.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PoiSet {
    /// Longitudes.
    pub lngs: Vec<f64>,
    /// Latitudes.
    pub lats: Vec<f64>,
    /// Per point, its label ("" when the source named none).
    pub names: Vec<String>,
}

impl PoiSet {
    /// Decodes a point blob (`web/public/landmarks/<city>.bin` or `art/<city>.bin`), checking its tag.
    ///
    /// Mirrors the tiler's `read_points`, plus the client-only trailing name blob.
    pub fn decode(bytes: &[u8], magic: &'static str) -> Result<Self, DecodeError> {
        let reader = Reader::new(bytes, magic);
        reader.magic(0, magic)?;
        let count = reader.usize(8)?;
        let origin_lng = reader.f64(16)?;
        let origin_lat = reader.f64(24)?;
        let scale = reader.f64(32)?;
        let mut cursor = usize::from(reader.u16(6)?);
        let mut lngs = Vec::with_capacity(count.min(bytes.len()));
        let mut lats = Vec::with_capacity(count.min(bytes.len()));
        let mut quantized_x = 0_i64;
        let mut quantized_y = 0_i64;
        for _ in 0..count {
            quantized_x += i64::from(zigzag_varint(bytes, &mut cursor));
            quantized_y += i64::from(zigzag_varint(bytes, &mut cursor));
            lngs.push(origin_lng + quantized_x as f64 * scale);
            lats.push(origin_lat + quantized_y as f64 * scale);
        }
        let mut names = Vec::with_capacity(count.min(bytes.len()));
        for _ in 0..count {
            let length = usize::from(reader.u16(cursor)?);
            cursor += 2;
            let text = String::from_utf8_lossy(reader.slice(cursor, length)?);
            // TextDecoder drops a leading byte order mark.
            names.push(text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned());
            cursor += length;
        }
        Ok(Self { lngs, lats, names })
    }
}

/// One set to look for along a route, and how near a point must come to count as passed.
#[derive(Clone, Copy, Debug)]
pub struct PoiSource<'a> {
    /// What the set holds.
    pub kind: PoiKind,
    /// The points.
    pub set: &'a PoiSet,
    /// The farthest a point may be from the walked line, in meters.
    pub threshold_meters: f64,
}

/// A point of interest a route walks past.
#[derive(Clone, Debug, PartialEq)]
pub struct PassedPoi {
    /// Its label.
    pub name: String,
    /// Which set it came from.
    pub kind: PoiKind,
    /// The step it is nearest.
    pub step_index: usize,
    /// How far along the route that nearest point is, in summed step lengths.
    pub along_meters: f64,
    /// Where it is.
    pub at: LatLng,
}

/// A step's polyline in travel order, with cumulative flat meters at each vertex.
struct StepPolyline {
    lngs: Vec<f64>,
    lats: Vec<f64>,
    cumulative: Vec<f64>,
    total: f64,
}

// A flat approximation is negligible at these lengths; returns the distance and the fraction along.
fn point_segment_meters(
    (lat, lng): (f64, f64),
    (a_lat, a_lng): (f64, f64),
    (b_lat, b_lng): (f64, f64),
    meters_per_lng: f64,
) -> (f64, f64) {
    let point_x = (lng - a_lng) * meters_per_lng;
    let point_y = (lat - a_lat) * METERS_PER_DEGREE_LAT;
    let delta_x = (b_lng - a_lng) * meters_per_lng;
    let delta_y = (b_lat - a_lat) * METERS_PER_DEGREE_LAT;
    let length_squared = delta_x * delta_x + delta_y * delta_y;
    let fraction = if length_squared > 0.0 {
        0_f64.max(1_f64.min((point_x * delta_x + point_y * delta_y) / length_squared))
    } else {
        0.0
    };
    (
        (point_x - fraction * delta_x).hypot(point_y - fraction * delta_y),
        fraction,
    )
}

/// The named points of each set within its threshold of the route's walked steps, set by set.
///
/// Rides, boats and station walks are skipped: a station walk is a straight chord under the
/// concourse, so it would report every statue above it. Per-set thresholds, because a landmark's
/// point is its lot centroid, set back from the frontage, unlike art.
pub fn passed_pois(graph: &Graph, result: &RouteResult, sets: &[PoiSource]) -> Vec<PassedPoi> {
    let (lats, lngs) = (&result.lats, &result.lngs);
    if lats.is_empty() {
        return Vec::new();
    }
    let mut south = f64::INFINITY;
    let mut north = f64::NEG_INFINITY;
    let mut west = f64::INFINITY;
    let mut east = f64::NEG_INFINITY;
    for (&lat, &lng) in lats.iter().zip(lngs) {
        south = south.min(lat);
        north = north.max(lat);
        west = west.min(lng);
        east = east.max(lng);
    }
    let center_lat = (south + north) / 2.0;
    let meters_per_lng =
        METERS_PER_DEGREE_LAT * ((center_lat * std::f64::consts::PI) / 180.0).cos();
    let max_threshold = sets
        .iter()
        .fold(0_f64, |largest, entry| largest.max(entry.threshold_meters));
    let margin_lat = max_threshold / METERS_PER_DEGREE_LAT;
    let margin_lng = max_threshold / meters_per_lng;

    let polylines: Vec<Option<StepPolyline>> = result
        .steps
        .iter()
        .map(|step| {
            if matches!(
                step.kind,
                EdgeKind::Ferry | EdgeKind::Board | EdgeKind::Ride | EdgeKind::Access
            ) {
                return None;
            }
            let (mut poly_lngs, mut poly_lats) = graph.edge_path(step.edge);
            if !step.forward {
                poly_lngs.reverse();
                poly_lats.reverse();
            }
            let mut cumulative = vec![0.0; poly_lngs.len()];
            for vertex in 1..poly_lngs.len() {
                let delta_x = (poly_lngs[vertex] - poly_lngs[vertex - 1]) * meters_per_lng;
                let delta_y = (poly_lats[vertex] - poly_lats[vertex - 1]) * METERS_PER_DEGREE_LAT;
                cumulative[vertex] = cumulative[vertex - 1] + delta_x.hypot(delta_y);
            }
            let total = cumulative.last().copied().unwrap_or(f64::NAN);
            Some(StepPolyline {
                lngs: poly_lngs,
                lats: poly_lats,
                cumulative,
                total,
            })
        })
        .collect();

    let mut step_start = Vec::with_capacity(result.steps.len());
    let mut running = 0.0;
    for step in &result.steps {
        step_start.push(running);
        running += step.length_meters;
    }

    let mut passed = Vec::new();
    for source in sets {
        let set = source.set;
        for (point, name) in set.names.iter().enumerate() {
            if name.is_empty() {
                continue;
            }
            let lat = set.lats[point];
            let lng = set.lngs[point];
            if lat < south - margin_lat
                || lat > north + margin_lat
                || lng < west - margin_lng
                || lng > east + margin_lng
            {
                continue;
            }
            let mut best = f64::INFINITY;
            let mut best_step = None;
            let mut best_along = 0.0;
            for (step, polyline) in polylines.iter().enumerate() {
                let Some(polyline) = polyline else {
                    continue;
                };
                for vertex in 1..polyline.lngs.len() {
                    let (distance, fraction) = point_segment_meters(
                        (lat, lng),
                        (polyline.lats[vertex - 1], polyline.lngs[vertex - 1]),
                        (polyline.lats[vertex], polyline.lngs[vertex]),
                        meters_per_lng,
                    );
                    if distance < best {
                        best = distance;
                        best_step = Some(step);
                        let along_polyline = polyline.cumulative[vertex - 1]
                            + fraction
                                * (polyline.cumulative[vertex] - polyline.cumulative[vertex - 1]);
                        let share = if polyline.total > 0.0 {
                            along_polyline / polyline.total
                        } else {
                            0.0
                        };
                        best_along = step_start[step] + share * result.steps[step].length_meters;
                    }
                }
            }
            if let Some(step_index) = best_step
                && best <= source.threshold_meters
            {
                passed.push(PassedPoi {
                    name: name.clone(),
                    kind: source.kind,
                    step_index,
                    along_meters: best_along,
                    at: LatLng { lat, lng },
                });
            }
        }
    }
    passed
}
