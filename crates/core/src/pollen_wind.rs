//! Wind near the route: plan once on the round core, recompute the wind-leaned pollen only for the
//! edges a detour could reach, from the z14 pollen-field tiles the map draws, and plan again on it.
//! A port of web/src/routing/pollen-wind.ts and the parts of web/src/pollen/ it reads.

use std::collections::HashSet;
use std::f64::consts::PI;
use std::sync::Arc;

use crate::alternatives::{FIXED_FACTORS, Plan};
use crate::cost::{Factor, Weights};
use crate::error::DecodeError;
use crate::graph::Graph;
use crate::js::js_round;
use crate::pollen::{DISPLAY_FULL, PollenField, PollenWind, SLOTS, dequantize, full_scale};
use crate::router::{Router, WindRequest};
use crate::search::{NodeHeap, RouteResult};
use crate::snap::Snap;
use crate::stepwise::pause;

/// Walking-network distance around a route within which edges get wind-leaned values.
pub const NEAR_METERS: f64 = 600.0;

const TILE_SIZE: usize = 256;
const WORLD_PIXELS: f64 = (TILE_SIZE << 14) as f64;
const SAMPLE_METERS: f64 = 5.0;
const METERS_PER_DEGREE_LAT: f64 = 111_320.0;
const EARTH_CIRCUMFERENCE: f64 = 40_075_016.686;
const HOUR_MS: f64 = 60.0 * 60.0 * 1000.0;
// Tiles are fetched this far around a near edge: the farthest tap, its fan and a bilinear read.
const TILE_REACH_METERS: f64 = 300.0;
const PLANE_CACHE: usize = 16;

// The wind's tail, shared with the map's shader (web/src/pollen/tail.ts).
pub(crate) const TAP_METERS: [f64; 8] = [15.0, 35.0, 60.0, 90.0, 125.0, 165.0, 215.0, 270.0];
const TAP_SPACING: [f64; 8] = [17.5, 22.5, 27.5, 32.5, 37.5, 45.0, 52.5, 42.5];
const DECAY_METERS: f64 = 100.0;
pub(crate) const FAN_DEGREES: f64 = 20.0;
// Calm air below this leaves the pollen by its trees; the tail is full from FULL_WIND up.
const CALM_WIND: f64 = 1.0;
const FULL_WIND: f64 = 5.0;

/// One hour's wind: the compass bearing it blows from, and its speed in m/s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wind {
    /// Degrees clockwise from north the wind comes from.
    pub from_deg: f64,
    /// Meters per second.
    pub speed: f64,
}

/// Reads one z14 pollen-field tile layer as 256x256 RGBA bytes, or None where the tile does not exist.
pub type TileLoader<'a> = dyn FnMut(usize, i64, i64) -> Result<Option<Vec<u8>>, DecodeError> + 'a;

/// What a wind plan did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindStats {
    /// Edges given windy values.
    pub near_edges: usize,
    /// Tile layers read this plan, not answered from the kept planes.
    pub tiles_fetched: usize,
    /// Plans run on a wind field.
    pub plans: usize,
}

/// The tail's weight for a wind speed: 0 in calm air, rising to 1 at 5 m/s, flat above.
pub fn tail_weight(speed: f64) -> f64 {
    1_f64.min(0_f64.max((speed - CALM_WIND) / (FULL_WIND - CALM_WIND)))
}

/// Each tap's weight and their sum, the share of a point's own pollen a full wind carries away.
pub(crate) struct Tail {
    pub(crate) weights: [f64; 8],
    pub(crate) carried: f64,
}

impl Tail {
    pub(crate) fn new() -> Self {
        let mut weights = [0.0; 8];
        for (tap, weight) in weights.iter_mut().enumerate() {
            *weight =
                (libm::exp(-TAP_METERS[tap] / DECAY_METERS) * TAP_SPACING[tap]) / DECAY_METERS;
        }
        let carried = weights.iter().fold(0.0, |sum, weight| sum + weight);
        Self { weights, carried }
    }
}

fn is_walk(graph: &Graph, edge: usize) -> bool {
    !matches!(
        graph.kind(edge),
        crate::graph::EdgeKind::Ferry
            | crate::graph::EdgeKind::Access
            | crate::graph::EdgeKind::Board
            | crate::graph::EdgeKind::Ride
    )
}

/// Whether an edge is walked in the open, as the tiler's per-edge rows count it.
fn is_open_walk(graph: &Graph, edge: usize) -> bool {
    is_walk(graph, edge) && !graph.is_tunnel(edge)
}

/// Both end nodes of every walking step of the routes, in first-seen order.
pub(crate) fn walk_nodes<'a>(
    graph: &Graph,
    routes: impl IntoIterator<Item = &'a RouteResult>,
) -> Vec<usize> {
    let mut seen = HashSet::new();
    let mut nodes = Vec::new();
    for route in routes {
        for step in &route.steps {
            if is_walk(graph, step.edge) {
                for node in [graph.node_a(step.edge), graph.node_b(step.edge)] {
                    if seen.insert(node) {
                        nodes.push(node);
                    }
                }
            }
        }
    }
    nodes
}

/// Marks every open walking edge with an end node within `radius` meters of walking network from a seed.
pub(crate) fn mark_near(graph: &Graph, seeds: &[usize], radius: f64, mask: &mut [u8]) {
    let mut distance = vec![f64::INFINITY; graph.node_count()];
    let mut heap = NodeHeap::new();
    for &seed in seeds {
        distance[seed] = 0.0;
        heap.push(0.0, seed);
    }
    while !heap.is_empty() {
        let meters = heap.peek_key();
        let node = heap.pop();
        if meters > distance[node] {
            continue;
        }
        for edge in graph.neighbors(node) {
            if !is_walk(graph, edge) {
                continue;
            }
            if mask[edge] == 0 && is_open_walk(graph, edge) {
                mask[edge] = 1;
            }
            let other = if graph.node_a(edge) == node {
                graph.node_b(edge)
            } else {
                graph.node_a(edge)
            };
            let reached = meters + graph.length(edge);
            if reached <= radius && reached < distance[other] {
                distance[other] = reached;
                heap.push(reached, other);
            }
        }
    }
}

pub(crate) fn pixel_x(lng: f64) -> f64 {
    ((lng + 180.0) / 360.0) * WORLD_PIXELS
}

pub(crate) fn pixel_y(lat: f64) -> f64 {
    let sine = libm::sin((lat * PI) / 180.0);
    (0.5 - libm::log((1.0 + sine) / (1.0 - sine)) / (4.0 * PI)) * WORLD_PIXELS
}

pub(crate) fn pixels_per_meter(lat: f64) -> f64 {
    WORLD_PIXELS / (EARTH_CIRCUMFERENCE * libm::cos((lat * PI) / 180.0))
}

// A segment's length in meters on the local tangent plane at its middle, as the tiler's.
fn segment_meters(lng0: f64, lat0: f64, lng1: f64, lat1: f64) -> f64 {
    let middle = (((lat0 + lat1) / 2.0) * PI) / 180.0;
    let east = (lng1 - lng0) * METERS_PER_DEGREE_LAT * libm::cos(middle);
    let north = (lat1 - lat0) * METERS_PER_DEGREE_LAT;
    libm::hypot(east, north)
}

/// The edge's sample points in z14 pixels: the middles of equal parts no longer than 5 m.
fn edge_samples(lngs: &[f64], lats: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let vertices = lngs.len();
    let mut lengths = vec![0.0; vertices.saturating_sub(1)];
    let mut vertex_x = vec![0.0; vertices];
    let mut vertex_y = vec![0.0; vertices];
    let mut total = 0.0;
    for vertex in 0..vertices {
        vertex_x[vertex] = pixel_x(lngs[vertex]);
        vertex_y[vertex] = pixel_y(lats[vertex]);
        if vertex + 1 < vertices {
            lengths[vertex] = segment_meters(
                lngs[vertex],
                lats[vertex],
                lngs[vertex + 1],
                lats[vertex + 1],
            );
            total += lengths[vertex];
        }
    }
    let parts = 1_f64.max((total / SAMPLE_METERS).ceil()) as usize;
    let mut xs = vec![0.0; parts];
    let mut ys = vec![0.0; parts];
    let mut segment = 0;
    let mut before = 0.0;
    for part in 0..parts {
        let along = (total * (part as f64 + 0.5)) / parts as f64;
        while segment + 1 < lengths.len() && before + lengths[segment] < along {
            before += lengths[segment];
            segment += 1;
        }
        let length = lengths.get(segment).copied().unwrap_or(0.0);
        if length > 0.0 {
            let fraction = 1_f64.min(0_f64.max((along - before) / length));
            xs[part] = vertex_x[segment] + (vertex_x[segment + 1] - vertex_x[segment]) * fraction;
            ys[part] = vertex_y[segment] + (vertex_y[segment + 1] - vertex_y[segment]) * fraction;
        } else {
            let vertex = segment.min(vertices - 1);
            xs[part] = vertex_x[vertex];
            ys[part] = vertex_y[vertex];
        }
    }
    (xs, ys)
}

/// One tile's summed pollen level per pixel.
pub(crate) type Plane = Arc<Vec<f32>>;

/// The day's summed pollen level per pixel over the given tiles; anything outside them reads 0.
pub(crate) struct Mosaic {
    plane: Vec<f32>,
    origin_x: f64,
    origin_y: f64,
    width: i64,
    height: i64,
}

impl Mosaic {
    pub(crate) fn new(planes: &[((i64, i64), Option<Plane>)]) -> Self {
        let present: Vec<(i64, i64, &Plane)> = planes
            .iter()
            .filter_map(|&((tile_x, tile_y), ref plane)| {
                plane.as_ref().map(|plane| (tile_x, tile_y, plane))
            })
            .collect();
        let tile = TILE_SIZE as i64;
        let (Some(low_x), Some(low_y), Some(high_x), Some(high_y)) = (
            present.iter().map(|entry| entry.0).min(),
            present.iter().map(|entry| entry.1).min(),
            present.iter().map(|entry| entry.0).max(),
            present.iter().map(|entry| entry.1).max(),
        ) else {
            return Self {
                plane: Vec::new(),
                origin_x: 0.0,
                origin_y: 0.0,
                width: 0,
                height: 0,
            };
        };
        let width = (high_x - low_x + 1) * tile;
        let height = (high_y - low_y + 1) * tile;
        let mut plane = vec![0_f32; (width * height) as usize];
        for (tile_x, tile_y, source) in present {
            let left = (tile_x - low_x) * tile;
            let top = (tile_y - low_y) * tile;
            for row in 0..TILE_SIZE {
                let at = ((top + row as i64) * width + left) as usize;
                plane[at..at + TILE_SIZE]
                    .copy_from_slice(&source[row * TILE_SIZE..(row + 1) * TILE_SIZE]);
            }
        }
        Self {
            plane,
            origin_x: (low_x * tile) as f64,
            origin_y: (low_y * tile) as f64,
            width,
            height,
        }
    }

    fn pixel(&self, pixel_x: i64, pixel_y: i64) -> f64 {
        if pixel_x < 0 || pixel_y < 0 || pixel_x >= self.width || pixel_y >= self.height {
            0.0
        } else {
            f64::from(self.plane[(pixel_y * self.width + pixel_x) as usize])
        }
    }

    /// Bilinear on linear values at pixel centers, as the tiler reads them.
    pub(crate) fn read(&self, global_x: f64, global_y: f64) -> f64 {
        let fraction_x = global_x - self.origin_x - 0.5;
        let fraction_y = global_y - self.origin_y - 0.5;
        let floor_x = fraction_x.floor();
        let floor_y = fraction_y.floor();
        let along_x = fraction_x - floor_x;
        let along_y = fraction_y - floor_y;
        let (x0, y0) = (floor_x as i64, floor_y as i64);
        if x0 >= 0 && y0 >= 0 && x0 + 1 < self.width && y0 + 1 < self.height {
            let index = (y0 * self.width + x0) as usize;
            let width = self.width as usize;
            let plane = &self.plane;
            f64::from(plane[index]) * (1.0 - along_x) * (1.0 - along_y)
                + f64::from(plane[index + 1]) * along_x * (1.0 - along_y)
                + f64::from(plane[index + width]) * (1.0 - along_x) * along_y
                + f64::from(plane[index + width + 1]) * along_x * along_y
        } else {
            self.pixel(x0, y0) * (1.0 - along_x) * (1.0 - along_y)
                + self.pixel(x0 + 1, y0) * along_x * (1.0 - along_y)
                + self.pixel(x0, y0 + 1) * (1.0 - along_x) * along_y
                + self.pixel(x0 + 1, y0 + 1) * along_x * along_y
        }
    }
}

/// One tile's summed level per pixel from its layers' RGBA bytes and the day's slot levels.
fn plane_of(layers: &[(usize, Option<Vec<u8>>)], levels: &[f64; SLOTS]) -> Option<Vec<f32>> {
    let mut plane: Option<Vec<f32>> = None;
    for (layer, rgba) in layers {
        let Some(rgba) = rgba else {
            continue;
        };
        let plane = plane.get_or_insert_with(|| vec![0.0; TILE_SIZE * TILE_SIZE]);
        for channel in 0..3 {
            let slot = layer * 3 + channel;
            let level = levels[slot];
            if level == 0.0 {
                continue;
            }
            let full = full_scale(slot);
            let mut scaled = [0_f32; 256];
            for byte in 1..=255_u8 {
                scaled[usize::from(byte)] = (dequantize(byte, full) * level) as f32;
            }
            for (pixel, total) in plane.iter_mut().enumerate() {
                *total += scaled[usize::from(rgba[pixel * 4 + channel])];
            }
        }
    }
    plane
}

const FAN_TURNS: [f64; 3] = [0.0, (FAN_DEGREES * PI) / 180.0, (-FAN_DEGREES * PI) / 180.0];

/// Each tap's three fan reads as meters east and south of the sample, toward where the wind comes from.
pub(crate) fn upwind_offsets(wind: &Wind) -> Vec<f64> {
    let bearing = (wind.from_deg * PI) / 180.0;
    let mut offsets = Vec::with_capacity(TAP_METERS.len() * FAN_TURNS.len() * 2);
    for meters in TAP_METERS {
        for turn in FAN_TURNS {
            offsets.push(libm::sin(bearing + turn) * meters);
            offsets.push(-libm::cos(bearing + turn) * meters);
        }
    }
    offsets
}

/// An edge's windy byte: each sample's core less what the wind takes, plus what it brings.
pub(crate) fn windy_byte(
    mosaic: &Mosaic,
    tail_taps: &Tail,
    (xs, ys): (&[f64], &[f64]),
    wind: &Wind,
    meters_to_pixels: f64,
    offsets: &[f64],
) -> u8 {
    let tail = tail_weight(wind.speed);
    let fans = FAN_TURNS.len();
    let mut sum = 0.0;
    for (&sample_x, &sample_y) in xs.iter().zip(ys) {
        let mut value = mosaic.read(sample_x, sample_y);
        if tail > 0.0 {
            let mut gathered = 0.0;
            for (tap, weight) in tail_taps.weights.iter().enumerate() {
                let mut fanned = 0.0;
                for turn in 0..fans {
                    let slot = (tap * fans + turn) * 2;
                    fanned += mosaic.read(
                        sample_x + offsets[slot] * meters_to_pixels,
                        sample_y + offsets[slot + 1] * meters_to_pixels,
                    );
                }
                gathered += (weight * fanned) / fans as f64;
            }
            value = value * (1.0 - tail_taps.carried * tail) + gathered * tail;
        }
        sum += value;
    }
    let mean = sum / xs.len() as f64;
    js_round(255.0 * 1_f64.min(mean / DISPLAY_FULL)) as u8
}

/// The winds to keep a row for, and each hour's row (None: the core, for calm air or no forecast).
pub(crate) fn wind_rows_for(winds: &[Option<Wind>]) -> (Vec<Wind>, Vec<Option<usize>>) {
    let mut kept: Vec<Wind> = Vec::new();
    let hour_row = winds
        .iter()
        .map(|wind| match wind {
            Some(wind) if tail_weight(wind.speed) != 0.0 => {
                let same = kept.iter().position(|other| {
                    other.from_deg == wind.from_deg
                        && tail_weight(other.speed) == tail_weight(wind.speed)
                });
                same.or_else(|| {
                    kept.push(*wind);
                    Some(kept.len() - 1)
                })
            }
            _ => None,
        })
        .collect();
    (kept, hour_row)
}

/// The planner's baseline weights: every back-off factor at 0, as its `scaled(0)`.
fn baseline_weights(weights: &Weights) -> Weights {
    let mut baseline = *weights;
    for factor in Factor::BY_KEY {
        if !FIXED_FACTORS.contains(&factor) {
            baseline.set(factor, 0.0);
        }
    }
    baseline
}

/// Tile planes kept between wind plans, oldest first.
pub(crate) struct PlaneCache {
    planes: Vec<(PlaneKey, Option<Plane>)>,
    /// Tile layers loaded so far, not answered from the kept planes.
    fetched: usize,
    /// Planes kept: at least the last plan's whole tile set, so a long walk does not evict its own.
    capacity: usize,
}

/// The day's levels and the tile a plane was summed for.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PlaneKey([u64; SLOTS], i64, i64);

impl Default for PlaneCache {
    fn default() -> Self {
        Self {
            planes: Vec::new(),
            fetched: 0,
            capacity: PLANE_CACHE,
        }
    }
}

impl PlaneCache {
    fn get(
        &mut self,
        key: PlaneKey,
        layers: &[usize],
        levels: &[f64; SLOTS],
        load: &mut TileLoader,
    ) -> Result<Option<Plane>, DecodeError> {
        if let Some(position) = self.planes.iter().position(|(kept, _)| *kept == key) {
            let entry = self.planes.remove(position);
            let plane = entry.1.clone();
            self.planes.push(entry);
            return Ok(plane);
        }
        let PlaneKey(_, tile_x, tile_y) = key;
        let read: Vec<(usize, Option<Vec<u8>>)> = layers
            .iter()
            .map(|&layer| Ok((layer, load(layer, tile_x, tile_y)?)))
            .collect::<Vec<Result<_, DecodeError>>>()
            .into_iter()
            .collect::<Result<_, _>>()?;
        self.fetched += layers.len();
        let plane = plane_of(&read, levels).map(Arc::new);
        self.planes.push((key, plane.clone()));
        while self.planes.len() > self.capacity {
            self.planes.remove(0);
        }
        Ok(plane)
    }
}

/// The wind rows with each edge in `near` recomputed: on the core row, or on `base`.
pub(crate) fn wind_rows(
    graph: &Graph,
    field: &PollenField,
    near: &[u8],
    winds: &[Wind],
    load: &mut TileLoader,
    planes: &mut PlaneCache,
    base: Option<&[Vec<u8>]>,
) -> Result<Vec<Vec<u8>>, DecodeError> {
    struct Sampled {
        edge: usize,
        xs: Vec<f64>,
        ys: Vec<f64>,
        scale: f64,
    }
    let mut sampled = Vec::new();
    let mut tiles = Vec::new();
    let mut seen = HashSet::new();
    let tile_size = TILE_SIZE as f64;
    for (edge, &flag) in near.iter().enumerate() {
        if flag == 0 {
            continue;
        }
        let (lngs, lats) = graph.edge_path(edge);
        let (xs, ys) = edge_samples(&lngs, &lats);
        let scale = pixels_per_meter(lats[0]);
        let reach = TILE_REACH_METERS * scale + 1.0;
        let mut min_x = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for (&sample_x, &sample_y) in xs.iter().zip(&ys) {
            min_x = min_x.min(sample_x);
            max_x = max_x.max(sample_x);
            min_y = min_y.min(sample_y);
            max_y = max_y.max(sample_y);
        }
        let first_x = ((min_x - reach) / tile_size).floor() as i64;
        let last_x = ((max_x + reach) / tile_size).floor() as i64;
        let first_y = ((min_y - reach) / tile_size).floor() as i64;
        let last_y = ((max_y + reach) / tile_size).floor() as i64;
        for tile_x in first_x..=last_x {
            for tile_y in first_y..=last_y {
                if seen.insert((tile_x, tile_y)) {
                    tiles.push((tile_x, tile_y));
                }
            }
        }
        sampled.push(Sampled {
            edge,
            xs,
            ys,
            scale,
        });
    }
    let levels = field.levels();
    let level_bits = levels.map(f64::to_bits);
    planes.capacity = PLANE_CACHE.max(tiles.len());
    // Every tile is asked for even after one fails, so a caller fetching asynchronously learns
    // the whole set from one pass.
    let read: Vec<((i64, i64), Option<Plane>)> = tiles
        .into_iter()
        .map(|(tile_x, tile_y)| {
            let plane = planes.get(
                PlaneKey(level_bits, tile_x, tile_y),
                field.layers(),
                levels,
                load,
            )?;
            Ok(((tile_x, tile_y), plane))
        })
        .collect::<Vec<Result<_, DecodeError>>>()
        .into_iter()
        .collect::<Result<_, _>>()?;
    let mosaic = Mosaic::new(&read);
    let tail = Tail::new();
    Ok(winds
        .iter()
        .enumerate()
        .map(|(index, wind)| {
            let mut row = base
                .and_then(|base| base.get(index))
                .map_or_else(|| field.row().to_vec(), Clone::clone);
            let offsets = upwind_offsets(wind);
            for entry in &sampled {
                row[entry.edge] = windy_byte(
                    &mosaic,
                    &tail,
                    (&entry.xs, &entry.ys),
                    wind,
                    entry.scale,
                    &offsets,
                );
            }
            row
        })
        .collect())
}

/// Everything the near set of a wind plan depends on.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WindKey {
    pub(crate) start: (usize, f64),
    pub(crate) dest: (usize, f64),
    pub(crate) weights: Weights,
    pub(crate) depart_hour: f64,
    pub(crate) winds: Vec<Option<Wind>>,
}

/// What the last wind plan kept, so the next minute's plan for the same walk skips its searches.
pub(crate) struct WindKeep {
    pub(crate) key: WindKey,
    // The generation of the day's field the rows were built on.
    pub(crate) field: u64,
    pub(crate) near: Vec<u8>,
    pub(crate) grown: bool,
    pub(crate) wind: PollenWind,
    pub(crate) ends: [usize; 2],
}

/// Whether a plan request should lean its pollen with the wind at all.
pub(crate) fn wind_applies(
    field: Option<&PollenField>,
    weights: &Weights,
    winds: &[Option<Wind>],
) -> bool {
    field.is_some()
        && weights.pollen > 0.0
        && winds
            .iter()
            .any(|wind| wind.is_some_and(|wind| tail_weight(wind.speed) > 0.0))
}

fn leaves_near(graph: &Graph, plan: &Plan, near: &[u8]) -> bool {
    plan.routes.iter().any(|route| {
        route
            .result
            .steps
            .iter()
            .any(|step| is_open_walk(graph, step.edge) && near[step.edge] == 0)
    })
}

impl Router {
    fn build_wind(
        &mut self,
        near: &[u8],
        base: Option<&[Vec<u8>]>,
        (winds, hour_row): (&[Wind], &[Option<usize>]),
        depart_ms: f64,
        load: &mut TileLoader,
    ) -> Result<PollenWind, DecodeError> {
        let field = self
            .fields
            .pollen
            .as_ref()
            .ok_or_else(|| DecodeError::Invalid("no pollen field to lean".to_owned()))?;
        let rows = wind_rows(
            &self.graph,
            field,
            near,
            winds,
            load,
            &mut self.wind_planes,
            base,
        )?;
        Ok(PollenWind {
            rows,
            hour_row: hour_row.to_vec(),
            depart_ms,
        })
    }

    /// Plans on the wind-leaned field: first routes on the core, the edges near them recomputed for
    /// each hour's wind, a plan on that, and one wider look if a card strays outside. A tile that
    /// fails to load leaves the plan on the core. With `waits`, a failed build pauses once and is
    /// tried again, for a host whose loader fails a tile it is still fetching.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn plan_with_wind(
        &mut self,
        start: &Snap,
        dest: &Snap,
        weights: &Weights,
        depart_ms: f64,
        request: WindRequest<'_>,
        preview: &mut dyn FnMut(&RouteResult),
        waits: bool,
    ) -> (Plan, Option<WindKeep>, WindStats) {
        let WindRequest {
            winds: input_winds,
            load,
        } = request;
        let (winds, hour_row) = wind_rows_for(input_winds);
        let key = WindKey {
            start: (start.edge, start.meters_from_a),
            dest: (dest.edge, dest.meters_from_a),
            weights: *weights,
            depart_hour: (depart_ms / HOUR_MS).floor(),
            winds: input_winds.to_vec(),
        };
        let mut stats = WindStats::default();
        let fetched_before = self.wind_planes.fetched;
        let generation = self.pollen_generation;

        let kept = self
            .wind_keep
            .take()
            .filter(|kept| kept.key == key && kept.field == generation);
        let (mut near, mut wind, mut grown) = match kept {
            Some(kept) => {
                // Same hour, but the departure minute moves with every re-plan.
                let wind = PollenWind {
                    depart_ms,
                    ..kept.wind
                };
                (kept.near, wind, kept.grown)
            }
            None => {
                self.set_pollen_wind(None);
                let full = self.search(start, dest, weights);
                if let Some(full) = &full {
                    preview(full);
                }
                pause().await;
                let baseline = self.search(start, dest, &baseline_weights(weights));
                pause().await;
                let mut near = vec![0_u8; self.graph.edge_count()];
                let seeds = walk_nodes(&self.graph, full.iter().chain(baseline.iter()));
                mark_near(&self.graph, &seeds, NEAR_METERS, &mut near);
                let mut built = self.build_wind(&near, None, (&winds, &hour_row), depart_ms, load);
                if built.is_err() && waits {
                    pause().await;
                    built = self.build_wind(&near, None, (&winds, &hour_row), depart_ms, load);
                }
                match built {
                    Ok(wind) => (near, wind, false),
                    Err(_) => {
                        self.set_pollen_wind(None);
                        stats.plans += 1;
                        let plan = self.plan_routes(start, dest, weights, preview).await;
                        return (plan, None, stats);
                    }
                }
            }
        };
        self.set_pollen_wind(Some(wind.clone()));
        stats.plans += 1;
        let mut plan = self.plan_routes(start, dest, weights, preview).await;
        if !grown && leaves_near(&self.graph, &plan, &near) {
            let mut wider = near.clone();
            let seeds = walk_nodes(&self.graph, plan.routes.iter().map(|route| &route.result));
            mark_near(&self.graph, &seeds, NEAR_METERS, &mut wider);
            let added: Vec<u8> = wider
                .iter()
                .zip(&near)
                .map(|(&flag, &before)| flag & (before ^ 1))
                .collect();
            let rows = (winds.as_slice(), hour_row.as_slice());
            let mut widened = self.build_wind(&added, Some(&wind.rows), rows, depart_ms, load);
            if widened.is_err() && waits {
                pause().await;
                widened = self.build_wind(&added, Some(&wind.rows), rows, depart_ms, load);
            }
            if let Ok(widened) = widened {
                near = wider;
                wind = widened;
                grown = true;
                self.set_pollen_wind(Some(wind.clone()));
                stats.plans += 1;
                plan = self.plan_routes(start, dest, weights, preview).await;
            }
        }
        stats.near_edges = near.iter().map(|&flag| usize::from(flag)).sum();
        stats.tiles_fetched = self.wind_planes.fetched - fetched_before;
        let keep = WindKeep {
            key,
            field: generation,
            near,
            grown,
            wind,
            ends: [start.edge, dest.edge],
        };
        (plan, Some(keep), stats)
    }

    /// Keeps the last wind plan's rows for a drag or pins only on a walk sharing an end with it, in
    /// the same departure hour and day's field, counting the hours from this departure; otherwise
    /// drops them.
    pub fn wind_for(&mut self, depart_ms: f64, ends: &[usize]) {
        let generation = self.pollen_generation;
        let has_field = self.fields.pollen.is_some();
        match self.wind_keep.as_mut() {
            None => {
                self.set_pollen_wind(None);
            }
            Some(keep)
                if has_field
                    && keep.field == generation
                    && (keep.wind.depart_ms / HOUR_MS).floor() == (depart_ms / HOUR_MS).floor()
                    && ends.iter().any(|edge| keep.ends.contains(edge)) =>
            {
                if keep.wind.depart_ms != depart_ms {
                    keep.wind.depart_ms = depart_ms;
                    let wind = keep.wind.clone();
                    self.set_pollen_wind(Some(wind));
                }
            }
            Some(_) => {
                self.wind_keep = None;
                self.set_pollen_wind(None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tail_carries_most_of_a_point_away() {
        let tail = Tail::new();
        assert!((tail.carried - 0.876).abs() < 1e-3, "{}", tail.carried);
        assert_eq!(tail_weight(0.5), 0.0);
        assert_eq!(tail_weight(3.0), 0.5);
        assert_eq!(tail_weight(9.0), 1.0);
    }

    #[test]
    fn calm_and_missing_hours_read_the_core_and_equal_winds_share_a_row() {
        let wind = |from_deg, speed| Some(Wind { from_deg, speed });
        let (kept, hour_row) =
            wind_rows_for(&[wind(250.0, 6.0), wind(250.0, 7.0), None, wind(10.0, 0.5)]);
        assert_eq!(kept.len(), 1);
        assert_eq!(hour_row, vec![Some(0), Some(0), None, None]);
    }

    #[test]
    fn an_empty_mosaic_reads_zero() {
        assert_eq!(Mosaic::new(&[((3, 4), None)]).read(800.0, 1100.0), 0.0);
    }
}
