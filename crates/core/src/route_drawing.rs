//! A route as the map draws it: the web's `src/routing/route-drawing.ts` (`buildDrawing`), the
//! track slicing of `src/subway/tracks.ts` and the route source's features of `src/map/route.ts`.
//!
//! Walked kinds draw their stored geometry; a ride borrows the agency's drawn track in the line's
//! color, so a ride's straight graph chords never show.

use serde_json::{Value, json};

use crate::graph::{EdgeKind, Graph};
use crate::js::{js_cos, js_hypot};
use crate::line_colors::LineColors;
use crate::polylines::Polyline;
use crate::search::{RouteResult, RouteStep};
use crate::snap::{LatLng, Snap, haversine_meters};
use crate::subway_features::Subway;
use crate::wash::Theme;

/// The fallback ride color, for a ride the timetable cannot name (`SUBWAY_COLOR`).
fn subway_color(theme: Theme) -> &'static str {
    match theme {
        Theme::Light => "#0062cf",
        Theme::Dark => "#4d94ff",
    }
}

/// The ferry lane color (`FERRY_COLOR`).
pub fn ferry_color(theme: Theme) -> &'static str {
    match theme {
        Theme::Light => "#2563eb",
        Theme::Dark => "#60a5fa",
    }
}

/// The route slate (`ROUTE_COLOR`).
pub const ROUTE_COLOR: &str = "#334155";

// A change on one platform set lands its alight and board dots meters apart; the board's wins.
const TRANSFER_METERS: f64 = 150.0;
const METERS_PER_DEGREE_LAT: f64 = 111_320.0;
// Real offsets are tens of meters; beyond this the projection hit the wrong stretch.
const MAX_STATION_OFFSET_METERS: f64 = 300.0;
// About a centimeter: only projection round-off.
const SAME_POINT_DEGREES: f64 = 1e-7;
const TAP_VERTICES: usize = 400;

// One drawn line's `[lng, lat]` positions.
type Line = Vec<[f64; 2]>;

/// How a drawn piece is stroked.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawMode {
    /// A walk, in the card's color.
    Walk,
    /// A boat, in the ferry blue.
    Ferry,
    /// The walk inside a complex from one platform to another, thin and dashed.
    Transfer,
    /// A ride, in the line's feed color.
    Ride(String),
}

/// One drawn piece of a route.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawStep {
    /// Longitudes.
    pub lngs: Vec<f64>,
    /// Latitudes.
    pub lats: Vec<f64>,
    /// How it is stroked.
    pub mode: DrawMode,
}

/// A dot where a ride boards or alights.
#[derive(Clone, Debug, PartialEq)]
pub struct StationDot {
    /// Where.
    pub at: LatLng,
    /// The line's feed color.
    pub color: String,
}

/// A route's drawing.
#[derive(Clone, Debug, PartialEq)]
pub struct RouteDrawing {
    /// The pieces, in route order.
    pub steps: Vec<DrawStep>,
    /// The board and alight dots.
    pub stations: Vec<StationDot>,
    /// One mark per change between two stations of a complex, midway along its connector.
    pub changes: Vec<LatLng>,
    /// Where the card's number badge sits: halfway along by length.
    pub badge: Option<LatLng>,
}

// The end edges are trimmed at the snap projections.
fn step_bounds(
    graph: &Graph,
    step: &RouteStep,
    index: usize,
    step_count: usize,
    start: &Snap,
    dest: &Snap,
) -> (f64, f64) {
    let edge_length = graph.length(step.edge);
    if step_count == 1 && start.edge == dest.edge {
        (
            start.meters_from_a.min(dest.meters_from_a),
            start.meters_from_a.max(dest.meters_from_a),
        )
    } else if index == 0 {
        if step.forward {
            (start.meters_from_a, edge_length)
        } else {
            (0.0, start.meters_from_a)
        }
    } else if index == step_count - 1 {
        if step.forward {
            (0.0, dest.meters_from_a)
        } else {
            (dest.meters_from_a, edge_length)
        }
    } else {
        (0.0, edge_length)
    }
}

struct Projection {
    along: f64,
    distance: f64,
    lat: f64,
    lng: f64,
    vertex: usize,
}

// The nearest point on `line`, in a planar frame scaled at the line's own latitude.
fn project(line: &Polyline, lat: f64, lng: f64) -> Option<Projection> {
    let count = line.lats.len();
    if count < 2 {
        return None;
    }
    let scale_lng = METERS_PER_DEGREE_LAT * js_cos(line.lats[0] * std::f64::consts::PI / 180.0);
    let to_x = |degrees: f64| degrees * scale_lng;
    let to_y = |degrees: f64| degrees * METERS_PER_DEGREE_LAT;
    let point_x = to_x(lng);
    let point_y = to_y(lat);
    let mut best: Option<Projection> = None;
    let mut cumulative = 0.0;
    let mut previous_x = to_x(line.lngs[0]);
    let mut previous_y = to_y(line.lats[0]);
    for vertex in 1..count {
        let current_x = to_x(line.lngs[vertex]);
        let current_y = to_y(line.lats[vertex]);
        let delta_x = current_x - previous_x;
        let delta_y = current_y - previous_y;
        let length_sq = delta_x * delta_x + delta_y * delta_y;
        let param = if length_sq > 0.0 {
            (((point_x - previous_x) * delta_x + (point_y - previous_y) * delta_y) / length_sq)
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        let closest_x = previous_x + param * delta_x;
        let closest_y = previous_y + param * delta_y;
        let distance = js_hypot(point_x - closest_x, point_y - closest_y);
        if best.as_ref().is_none_or(|best| distance < best.distance) {
            let segment = length_sq.sqrt();
            best = Some(Projection {
                along: cumulative + param * segment,
                distance,
                lat: line.lats[vertex - 1] + param * (line.lats[vertex] - line.lats[vertex - 1]),
                lng: line.lngs[vertex - 1] + param * (line.lngs[vertex] - line.lngs[vertex - 1]),
                vertex,
            });
        }
        cumulative += length_sq.sqrt();
        previous_x = current_x;
        previous_y = current_y;
    }
    best
}

// Hung off the station points, not the projections, or the ride floats clear of the walk to it.
fn slice_between(
    line: &Polyline,
    board: &Projection,
    alight: &Projection,
    from: LatLng,
    to: LatLng,
) -> Polyline {
    let forward = board.along <= alight.along;
    let (first, last) = if forward {
        (board, alight)
    } else {
        (alight, board)
    };
    let mut track: Vec<(f64, f64)> = Vec::new();
    // A projection on a vertex is that vertex, so the interior run would repeat it.
    let mut push = |lng: f64, lat: f64| {
        if track.last() != Some(&(lng, lat)) {
            track.push((lng, lat));
        }
    };
    push(first.lng, first.lat);
    for vertex in first.vertex..last.vertex {
        push(line.lngs[vertex], line.lats[vertex]);
    }
    push(last.lng, last.lat);
    if !forward {
        track.reverse();
    }
    let mut lngs: Vec<f64> = track.iter().map(|&(lng, _)| lng).collect();
    let mut lats: Vec<f64> = track.iter().map(|&(_, lat)| lat).collect();
    let apart = |lng: f64, lat: f64, point: LatLng| {
        (lng - point.lng).abs() > SAME_POINT_DEGREES || (lat - point.lat).abs() > SAME_POINT_DEGREES
    };
    if apart(lngs[0], lats[0], from) {
        lngs.insert(0, from.lng);
        lats.insert(0, from.lat);
    }
    let end = lngs.len() - 1;
    if apart(lngs[end], lats[end], to) {
        lngs.push(to.lng);
        lats.push(to.lat);
    }
    Polyline { lngs, lats }
}

/// The stretch of the variant both stations sit nearest, since branches differ; None means draw
/// the chord.
fn slice_track(lines: &[&Polyline], board: LatLng, alight: LatLng) -> Option<Polyline> {
    let mut best: Option<(&Polyline, Projection, Projection)> = None;
    let mut best_offset = f64::INFINITY;
    for line in lines {
        let (Some(from), Some(to)) = (
            project(line, board.lat, board.lng),
            project(line, alight.lat, alight.lng),
        ) else {
            continue;
        };
        let offset = from.distance.max(to.distance);
        if offset < best_offset {
            best_offset = offset;
            best = Some((line, from, to));
        }
    }
    match best {
        Some((line, from, to)) if best_offset <= MAX_STATION_OFFSET_METERS => {
            Some(slice_between(line, &from, &to, board, alight))
        }
        _ => None,
    }
}

// Gathered so the whole leg lies on one drawn track rather than per-hop projections.
struct RideLeg {
    route: Option<(String, String)>,
    lngs: Vec<f64>,
    lats: Vec<f64>,
}

fn length_of(lats: &[f64], lngs: &[f64]) -> Vec<f64> {
    (1..lats.len())
        .map(|vertex| {
            haversine_meters(
                lats[vertex - 1],
                lngs[vertex - 1],
                lats[vertex],
                lngs[vertex],
            )
        })
        .collect()
}

// Interpolated, since a connector is often one straight segment with no vertex near its middle.
fn halfway(step: &DrawStep) -> LatLng {
    let spans = length_of(&step.lats, &step.lngs);
    let total: f64 = spans.iter().sum();
    let mut running = 0.0;
    for vertex in 1..step.lats.len() {
        let span = spans[vertex - 1];
        if span > 0.0 && running + span >= total / 2.0 {
            let share = (total / 2.0 - running) / span;
            return LatLng {
                lat: step.lats[vertex - 1] + share * (step.lats[vertex] - step.lats[vertex - 1]),
                lng: step.lngs[vertex - 1] + share * (step.lngs[vertex] - step.lngs[vertex - 1]),
            };
        }
        running += span;
    }
    LatLng {
        lat: step.lats[0],
        lng: step.lngs[0],
    }
}

// By length, not vertex count, so a mostly-ridden route's badge doesn't land near an end.
fn midpoint_of(steps: &[DrawStep]) -> Option<LatLng> {
    let spans: Vec<f64> = steps
        .iter()
        .map(|step| length_of(&step.lats, &step.lngs).iter().sum())
        .collect();
    let total: f64 = spans.iter().sum();
    let mut running = 0.0;
    for (index, step) in steps.iter().enumerate() {
        if running + spans[index] < total / 2.0 {
            running += spans[index];
            continue;
        }
        for vertex in 1..step.lats.len() {
            let segment = haversine_meters(
                step.lats[vertex - 1],
                step.lngs[vertex - 1],
                step.lats[vertex],
                step.lngs[vertex],
            );
            if running + segment >= total / 2.0 {
                return Some(LatLng {
                    lat: step.lats[vertex],
                    lng: step.lngs[vertex],
                });
            }
            running += segment;
        }
    }
    steps.last().map(|last| LatLng {
        lat: last.lats[0],
        lng: last.lngs[0],
    })
}

/// A route's drawing, its rides along `tracks` where they are read (chords until then); an
/// unnamed ride wears the subway blue of `theme`.
pub fn build_drawing(
    graph: &Graph,
    result: &RouteResult,
    tracks: Option<&Subway>,
    theme: Theme,
) -> RouteDrawing {
    let mut draw: Vec<DrawStep> = Vec::new();
    let mut stations: Vec<StationDot> = Vec::new();
    let mut changes: Vec<LatLng> = Vec::new();
    let step_count = result.steps.len();
    let mut leg: Option<RideLeg> = None;
    // The index in `draw` of a connector since the last ride, whose far end waits for the next
    // ride's first dot.
    let mut connector: Option<usize> = None;

    // Dots go where the drawing ends, not where the platform node sits.
    let close_leg = |leg: &mut Option<RideLeg>,
                     draw: &mut Vec<DrawStep>,
                     stations: &mut Vec<StationDot>,
                     changes: &mut Vec<LatLng>,
                     connector: &mut Option<usize>| {
        let Some(ride) = leg.take() else {
            return;
        };
        let color = ride.route.as_ref().map_or_else(
            || subway_color(theme).to_owned(),
            |(_, color)| color.clone(),
        );
        let board = LatLng {
            lat: ride.lats[0],
            lng: ride.lngs[0],
        };
        let alight = LatLng {
            lat: ride.lats[ride.lats.len() - 1],
            lng: ride.lngs[ride.lngs.len() - 1],
        };
        let track = match (tracks, &ride.route) {
            (Some(tracks), Some((short_name, route_color))) => {
                slice_track(&tracks.track_shapes(short_name, route_color), board, alight)
            }
            _ => None,
        };
        let drawn = track.unwrap_or(Polyline {
            lngs: ride.lngs,
            lats: ride.lats,
        });
        let last = drawn.lats.len() - 1;
        let board_dot = StationDot {
            at: LatLng {
                lat: drawn.lats[0],
                lng: drawn.lngs[0],
            },
            color: color.clone(),
        };
        let alight_dot = StationDot {
            at: LatLng {
                lat: drawn.lats[last],
                lng: drawn.lngs[last],
            },
            color: color.clone(),
        };
        draw.push(DrawStep {
            lngs: drawn.lngs,
            lats: drawn.lats,
            mode: DrawMode::Ride(color),
        });
        if let Some(index) = connector.take() {
            // Its two platforms keep a dot each, and the connector meets both.
            let piece = &mut draw[index];
            let end = piece.lats.len() - 1;
            piece.lats[end] = board_dot.at.lat;
            piece.lngs[end] = board_dot.at.lng;
            changes.push(halfway(piece));
        } else if stations.last().is_some_and(|previous| {
            haversine_meters(
                previous.at.lat,
                previous.at.lng,
                board_dot.at.lat,
                board_dot.at.lng,
            ) < TRANSFER_METERS
        }) {
            stations.pop();
        }
        stations.push(board_dot);
        stations.push(alight_dot);
    };

    for (index, step) in result.steps.iter().enumerate() {
        let (from_meters, to_meters) =
            step_bounds(graph, step, index, step_count, &result.start, &result.dest);
        let (mut lngs, mut lats) = graph.sub_edge_path_as_web(step.edge, from_meters, to_meters);
        if !step.forward {
            lngs.reverse();
            lats.reverse();
        }
        if lngs.len() < 2 {
            continue;
        }
        let kind = graph.kind(step.edge);
        if kind == EdgeKind::Ride {
            if graph.is_stay_aboard(step.edge) {
                // Closing the leg on a stay-aboard step would split the ride per hop.
                continue;
            }
            let route = graph
                .route_of(step.edge)
                .map(|route| (route.short_name.clone(), route.color.clone()));
            let same = leg.as_ref().is_some_and(|ride| {
                ride.route.as_ref().map(|(name, _)| name) == route.as_ref().map(|(name, _)| name)
            });
            if !same {
                close_leg(
                    &mut leg,
                    &mut draw,
                    &mut stations,
                    &mut changes,
                    &mut connector,
                );
                leg = Some(RideLeg {
                    route,
                    lngs: Vec::new(),
                    lats: Vec::new(),
                });
            }
            let ride = leg.as_mut().expect("a ride leg");
            // The hops share their junction vertex, which is the platform they both call at.
            let from = usize::from(!ride.lngs.is_empty());
            ride.lngs.extend_from_slice(&lngs[from..]);
            ride.lats.extend_from_slice(&lats[from..]);
            continue;
        }
        close_leg(
            &mut leg,
            &mut draw,
            &mut stations,
            &mut changes,
            &mut connector,
        );
        if graph.is_station_transfer(step.edge) {
            // From the alight's dot to the next board's, whichever way the edge is stored.
            if let Some(from) = stations.last() {
                lngs[0] = from.at.lng;
                lats[0] = from.at.lat;
            }
            draw.push(DrawStep {
                lngs,
                lats,
                mode: DrawMode::Transfer,
            });
            if let Some(previous) = connector.take() {
                changes.push(halfway(&draw[previous]));
            }
            connector = Some(draw.len() - 1);
            continue;
        }
        draw.push(DrawStep {
            lngs,
            lats,
            mode: if kind == EdgeKind::Ferry {
                DrawMode::Ferry
            } else {
                DrawMode::Walk
            },
        });
    }
    close_leg(
        &mut leg,
        &mut draw,
        &mut stations,
        &mut changes,
        &mut connector,
    );
    if let Some(previous) = connector.take() {
        changes.push(halfway(&draw[previous]));
    }
    let badge = midpoint_of(&draw);
    RouteDrawing {
        steps: draw,
        stations,
        changes,
        badge,
    }
}

/// One route to draw: the chosen or highlighted one, or an alternative drawn faint and thin.
pub struct RouteBand<'a> {
    /// Its pieces.
    pub steps: &'a [DrawStep],
    /// The card's color.
    pub color: String,
    /// Drawn as the selected route.
    pub selected: bool,
}

/// An alternative's tap line: its path and its card's index.
pub struct RouteHit<'a> {
    /// Latitudes.
    pub lats: &'a [f64],
    /// Longitudes.
    pub lngs: &'a [f64],
    /// The card's index.
    pub index: usize,
    /// The card's color.
    pub color: String,
}

fn step_color(
    step: &DrawStep,
    band: &RouteBand<'_>,
    theme: Theme,
    colors: &mut LineColors,
) -> String {
    match &step.mode {
        DrawMode::Walk | DrawMode::Transfer => band.color.clone(),
        DrawMode::Ferry => ferry_color(theme).to_owned(),
        DrawMode::Ride(color) => colors.line(color, theme),
    }
}

fn properties(kind: &str, band: &str, color: &str, index: i64) -> Value {
    json!({"kind": kind, "band": band, "color": color, "index": index})
}

// Thinned to a few hundred vertices, since this is hit-testing, not drawing.
fn thinned(lats: &[f64], lngs: &[f64]) -> Vec<[f64; 2]> {
    let stride = lats.len().div_ceil(TAP_VERTICES).max(1);
    let mut positions: Vec<[f64; 2]> = (0..lats.len())
        .step_by(stride)
        .map(|vertex| [lngs[vertex], lats[vertex]])
        .collect();
    if let Some(last) = lats.len().checked_sub(1) {
        positions.push([lngs[last], lats[last]]);
    }
    positions
}

/// The `route` source's features (`routeFeatures`): the connector from the asked-for point to the
/// street, each band's pieces merged per color so one line ridden is cased whole, and one tap line
/// per alternative.
pub fn route_features(
    bands: &[RouteBand<'_>],
    connector: Option<(LatLng, LatLng)>,
    hits: &[RouteHit<'_>],
    theme: Theme,
) -> Vec<Value> {
    let mut colors = LineColors::default();
    let mut features = Vec::new();
    if let Some((from, to)) = connector {
        features.push(json!({
            "type": "Feature",
            "geometry": {"type": "LineString", "coordinates": [[from.lng, from.lat], [to.lng, to.lat]]},
            "properties": properties("connector", "selected", "", -1),
        }));
    }
    for band in bands {
        let mut pieces: Vec<(&str, String, Vec<Line>)> = Vec::new();
        for step in band.steps {
            let kind = if step.mode == DrawMode::Transfer {
                "transfer"
            } else {
                "line"
            };
            let color = step_color(step, band, theme, &mut colors);
            let coordinates: Vec<[f64; 2]> = step
                .lngs
                .iter()
                .zip(&step.lats)
                .map(|(&lng, &lat)| [lng, lat])
                .collect();
            match pieces
                .iter_mut()
                .find(|(piece_kind, piece_color, _)| *piece_kind == kind && *piece_color == color)
            {
                Some((_, _, lines)) => lines.push(coordinates),
                None => pieces.push((kind, color, vec![coordinates])),
            }
        }
        let band_name = if band.selected { "selected" } else { "alt" };
        for (kind, color, lines) in pieces {
            features.push(json!({
                "type": "Feature",
                "geometry": {"type": "MultiLineString", "coordinates": lines},
                "properties": properties(kind, band_name, &color, -1),
            }));
        }
    }
    for hit in hits {
        features.push(json!({
            "type": "Feature",
            "geometry": {"type": "LineString", "coordinates": thinned(hit.lats, hit.lngs)},
            "properties": properties("hit", "alt", &hit.color, hit.index as i64),
        }));
    }
    features
}

/// Features as a GeoJSON `FeatureCollection`'s bytes.
pub fn feature_collection(features: Vec<Value>) -> Vec<u8> {
    serde_json::to_vec(&json!({"type": "FeatureCollection", "features": features}))
        .expect("GeoJSON serializes")
}

#[cfg(test)]
mod tests {
    use super::*;

    // The cases of web/src/map/route.test.ts.
    fn step(mode: DrawMode, points: &[(f64, f64)]) -> DrawStep {
        DrawStep {
            lngs: points.iter().map(|&(lng, _)| lng).collect(),
            lats: points.iter().map(|&(_, lat)| lat).collect(),
            mode,
        }
    }

    fn steps() -> Vec<DrawStep> {
        vec![
            step(DrawMode::Walk, &[(-74.0, 40.7), (-74.001, 40.701)]),
            step(
                DrawMode::Ride("#ee352e".to_owned()),
                &[(-74.001, 40.701), (-74.01, 40.71)],
            ),
            step(DrawMode::Transfer, &[(-74.01, 40.71), (-74.011, 40.71)]),
            step(DrawMode::Walk, &[(-74.011, 40.71), (-74.012, 40.711)]),
            step(DrawMode::Ferry, &[(-74.012, 40.711), (-74.02, 40.72)]),
        ]
    }

    #[test]
    fn pieces_of_one_color_become_one_feature_in_the_theme_s_color() {
        let steps = steps();
        let band = RouteBand {
            steps: &steps,
            color: ROUTE_COLOR.to_owned(),
            selected: true,
        };
        let features = route_features(&[band], None, &[], Theme::Dark);
        let lines: Vec<(String, String, usize)> = features
            .iter()
            .map(|feature| {
                (
                    feature["properties"]["kind"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    feature["properties"]["color"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    feature["geometry"]["coordinates"]
                        .as_array()
                        .map_or(0, Vec::len),
                )
            })
            .collect();
        let ride = LineColors::default().line("#ee352e", Theme::Dark);
        assert_eq!(
            lines,
            [
                ("line".to_owned(), ROUTE_COLOR.to_owned(), 2),
                ("line".to_owned(), ride, 1),
                ("transfer".to_owned(), ROUTE_COLOR.to_owned(), 1),
                ("line".to_owned(), ferry_color(Theme::Dark).to_owned(), 1),
            ]
        );
        assert_eq!(
            features[0]["geometry"]["coordinates"][0],
            json!([[-74.0, 40.7], [-74.001, 40.701]])
        );
    }

    #[test]
    fn an_alternative_is_its_own_band_with_a_tap_line_carrying_its_index() {
        let steps = steps();
        let band = RouteBand {
            steps: &steps,
            color: "#0ea5e9".to_owned(),
            selected: false,
        };
        let hit = RouteHit {
            lats: &[40.7, 40.71],
            lngs: &[-74.0, -74.01],
            index: 2,
            color: "#0ea5e9".to_owned(),
        };
        let connector = (
            LatLng {
                lat: 40.7,
                lng: -74.0,
            },
            LatLng {
                lat: 40.7001,
                lng: -74.0002,
            },
        );
        let features = route_features(&[band], Some(connector), &[hit], Theme::Light);
        assert_eq!(features[0]["properties"]["kind"], "connector");
        assert!(
            features
                .iter()
                .filter(|feature| feature["properties"]["kind"] == "line")
                .all(|feature| feature["properties"]["band"] == "alt")
        );
        assert_eq!(
            features.last().map(|feature| &feature["properties"]),
            Some(&json!({"kind": "hit", "band": "alt", "color": "#0ea5e9", "index": 2}))
        );
    }

    #[test]
    fn a_long_tap_line_is_thinned_but_keeps_its_end() {
        let lats: Vec<f64> = (0..1001).map(|index| f64::from(index) * 1e-5).collect();
        let positions = thinned(&lats, &lats);
        assert_eq!(positions.len(), 335);
        assert_eq!(positions.last(), Some(&[0.01, 0.01]));
    }
}
