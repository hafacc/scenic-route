//! Tree cover lines: the stretches of path under a crown, as vector tiles at level 12.
//!
//! A port of what `web/components/tree-cover-layer.svelte` feeds MapLibre: the CRUN reader
//! (`web/src/routing/canopy-runs.ts`), the cell-at-a-time cutting of
//! `web/src/tiles/canopy-strokes.ts`, the chaining and packing of `chain.ts` and `path-strokes.ts`
//! over `box-grid.ts`, and the tile encoding of `stroke-grid.ts`. The points are kept at single
//! precision, as the web keeps them, so each tile comes out byte for byte the same.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use crate::js::{js_hypot, js_round};
use crate::mvt::{TileFeature, VECTOR_EXTENT, encode_vector_tile, project_x, project_y};
use crate::street_score::{street_width, unproject_lat, unproject_lng};
use crate::{DecodeError, Graph, TileId};

/// The one tile level the tree cover lines are cut and encoded at; they show from a level deeper.
pub const TREE_COVER_LEVEL: u32 = 12;

/// The source layer device-made stroke tiles write their lines into.
pub const STROKES_SOURCE_LAYER: &str = "strokes";

const MAGIC: &[u8; 4] = b"CRUN";
const FORMAT_VERSION: u16 = 2;
const HEADER_BYTES: usize = 36;
const DRAWN_FLAG: u64 = 0x1;
const JOINED_FLAG: u64 = 0x2;
const FLAG_BITS: u32 = 2;

// Degrees an edge cell spans: about 500 m north to south.
const CELL_DEGREES: f64 = 0.0045;
// About a screen and its surround at the layer's lowest zoom; past it the oldest cell is cut again.
const CELL_CACHE_LIMIT: usize = 1024;
const TILE_PIXELS: f64 = 256.0;
// The stroke grid's cell, as the shed decks size theirs.
const TARGET_CELL_METERS: f64 = 500.0;
const EARTH_CIRCUMFERENCE_METERS: f64 = 40_075_016.686;
// Where a path is first drawn as lines; the image stands in further out.
const STROKE_MIN_ZOOM: f64 = 14.0;
const STROKE_HANDOFF_ZOOM: f64 = STROKE_MIN_ZOOM - 0.5;

const HEAD_ROUND: u8 = 0x1;
const TAIL_ROUND: u8 = 0x2;
const CLOSED: u8 = 0x4;

/// A region's canopy runs (`routing/<region>.canopy.bin`): which stretches of which edges lie
/// under a crown, sampled along one routing graph.
#[derive(Clone, Debug)]
pub struct CanopyRuns {
    graph_key_hash: String,
    edge_count: u32,
    edge_order_hash: u32,
    bytes: Vec<u8>,
    // Each covered edge, ascending, and where its record's sample count starts.
    edges: Vec<u32>,
    offsets: Vec<u32>,
}

fn cut_short() -> DecodeError {
    DecodeError::Invalid("canopy-runs file ends mid-record".to_owned())
}

// Unsigned LEB128, checked against the end.
fn varint(bytes: &[u8], cursor: &mut usize) -> Result<u64, DecodeError> {
    let mut value: u64 = 0;
    let mut shift = 0;
    loop {
        let byte = *bytes.get(*cursor).ok_or_else(cut_short)?;
        *cursor += 1;
        if shift >= 63 {
            return Err(DecodeError::Invalid(
                "a canopy-runs varint runs past 63 bits".to_owned(),
            ));
        }
        value |= u64::from(byte & 0x7f) << shift;
        shift += 7;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
}

// An already-checked record's varint.
fn checked_varint(bytes: &[u8], cursor: &mut usize) -> u64 {
    varint(bytes, cursor).unwrap_or_default()
}

impl CanopyRuns {
    /// Decodes a CRUN v2 file, checking every count against the bytes.
    pub fn decode(bytes: Vec<u8>) -> Result<Self, DecodeError> {
        let u16_at = |offset: usize| {
            bytes
                .get(offset..offset + 2)
                .map(|field| u16::from_le_bytes([field[0], field[1]]))
        };
        let u32_at = |offset: usize| {
            bytes
                .get(offset..offset + 4)
                .map(|field| u32::from_le_bytes([field[0], field[1], field[2], field[3]]))
        };
        if bytes.len() < HEADER_BYTES
            || bytes.get(..4) != Some(MAGIC.as_slice())
            || u16_at(4) != Some(FORMAT_VERSION)
            || u16_at(6) != Some(HEADER_BYTES as u16)
        {
            return Err(DecodeError::Invalid(format!(
                "not a v{FORMAT_VERSION} canopy-runs file"
            )));
        }
        let field = |offset: usize| u32_at(offset).unwrap_or_default();
        let edge_count = field(8);
        let covered = field(12) as usize;
        // A record is five bytes at the least.
        if covered > (bytes.len() - HEADER_BYTES) / 5 {
            return Err(cut_short());
        }
        let mut edges = Vec::with_capacity(covered);
        let mut offsets = Vec::with_capacity(covered);
        let mut cursor = HEADER_BYTES;
        let mut edge: u64 = 0;
        let mut runs: u64 = 0;
        for record in 0..covered {
            let delta = varint(&bytes, &mut cursor)?;
            edge += delta;
            if edge >= u64::from(edge_count) || (record > 0 && delta == 0) {
                return Err(DecodeError::Invalid(format!(
                    "canopy-runs record {record} names edge {edge}"
                )));
            }
            edges.push(edge as u32);
            offsets.push(cursor as u32);
            let samples = varint(&bytes, &mut cursor)?;
            let count = varint(&bytes, &mut cursor)? / 2;
            if samples == 0 || count == 0 || count > samples {
                return Err(DecodeError::Invalid(format!(
                    "canopy-runs record {record} has {count} runs of {samples} samples"
                )));
            }
            runs += count;
            let mut end = 0;
            for _ in 0..count {
                let start = end + varint(&bytes, &mut cursor)?;
                let length = varint(&bytes, &mut cursor)? >> FLAG_BITS;
                end = start + length;
                if length == 0 || end > samples {
                    return Err(DecodeError::Invalid(format!(
                        "canopy-runs record {record} runs to sample {end} of {samples}"
                    )));
                }
            }
        }
        if cursor != bytes.len() || runs != u64::from(field(24)) {
            return Err(DecodeError::Invalid(
                "canopy-runs records do not fill the file its header describes".to_owned(),
            ));
        }
        Ok(Self {
            graph_key_hash: format!("{:08x}{:08x}", field(20), field(16)),
            edge_count,
            edge_order_hash: field(32),
            bytes,
            edges,
            offsets,
        })
    }

    /// Whether these runs were sampled along `graph`: its key space, edge count and edge order.
    pub fn same_graph(&self, graph: &Graph) -> bool {
        graph.identity().key_hash == self.graph_key_hash
            && graph.edge_count() == self.edge_count as usize
            && edge_order_hash(graph) == self.edge_order_hash
    }

    // The drawn stretches of one record's edge, as fractions of its length: its runs with the
    // gaps the tiler bridged, out to a node it joined through.
    fn stretches(&self, record: usize) -> Vec<(f64, f64)> {
        let mut cursor = self.offsets[record] as usize;
        let samples = checked_varint(&self.bytes, &mut cursor);
        let packed = checked_varint(&self.bytes, &mut cursor);
        let tail_joined = packed % 2 == 1;
        let mut starts = Vec::new();
        let mut counts = Vec::new();
        let mut drawn = Vec::new();
        let mut joined = Vec::new();
        let mut end = 0;
        for _ in 0..packed / 2 {
            let start = end + checked_varint(&self.bytes, &mut cursor);
            let flagged = checked_varint(&self.bytes, &mut cursor);
            starts.push(start);
            counts.push(flagged >> FLAG_BITS);
            drawn.push(flagged & DRAWN_FLAG != 0);
            joined.push(flagged & JOINED_FLAG != 0);
            end = start + (flagged >> FLAG_BITS);
        }
        let mut stretches = Vec::new();
        let Some(last) = starts.len().checked_sub(1) else {
            return stretches;
        };
        for run in 0..=last {
            let opens = run == 0 || !joined[run];
            if opens && drawn[run] {
                let from = if run == 0 && joined[0] {
                    0
                } else {
                    starts[run]
                };
                let mut end = run;
                while end < last && joined[end + 1] {
                    end += 1;
                }
                let to = if end == last && tail_joined {
                    samples
                } else {
                    starts[end] + counts[end]
                };
                stretches.push((from as f64 / samples as f64, to as f64 / samples as f64));
            }
        }
        stretches
    }
}

/// FNV-1a 32 over the graph's edges' node pairs in order, as the tiler hashed them.
fn edge_order_hash(graph: &Graph) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for edge in 0..graph.edge_count() {
        hash = (hash ^ graph.node_a(edge) as u32).wrapping_mul(0x0100_0193);
        hash = (hash ^ graph.node_b(edge) as u32).wrapping_mul(0x0100_0193);
    }
    hash
}

/// A uniform grid over boxes (min x, min y, max x, max y each): `web/src/tiles/box-grid.ts`.
#[derive(Clone, Debug)]
struct BoxGrid {
    cell_size: f64,
    origin_x: f64,
    origin_y: f64,
    columns: usize,
    rows: usize,
    // columns * rows + 1 offsets into `boxes`.
    starts: Vec<u32>,
    // Box ids grouped by cell; a box sits in every cell it touches.
    boxes: Vec<u32>,
}

impl BoxGrid {
    fn empty() -> Self {
        Self {
            cell_size: 1.0,
            origin_x: 0.0,
            origin_y: 0.0,
            columns: 0,
            rows: 0,
            starts: vec![0],
            boxes: Vec::new(),
        }
    }

    fn new(boxes: &[f64], cell_size: f64) -> Self {
        let count = boxes.len() / 4;
        if count == 0 {
            return Self::empty();
        }
        let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
        let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for corners in boxes.as_chunks::<4>().0 {
            min_x = min_x.min(corners[0]);
            min_y = min_y.min(corners[1]);
            max_x = max_x.max(corners[2]);
            max_y = max_y.max(corners[3]);
        }
        let origin_x = (min_x / cell_size).floor() * cell_size;
        let origin_y = (min_y / cell_size).floor() * cell_size;
        let columns = ((max_x - origin_x) / cell_size).floor() as usize + 1;
        let rows = ((max_y - origin_y) / cell_size).floor() as usize + 1;
        let span = |corners: &[f64]| {
            (
                ((corners[0] - origin_x) / cell_size).floor() as usize,
                ((corners[1] - origin_y) / cell_size).floor() as usize,
                ((corners[2] - origin_x) / cell_size).floor() as usize,
                ((corners[3] - origin_y) / cell_size).floor() as usize,
            )
        };
        let mut starts = vec![0_u32; columns * rows + 1];
        for corners in boxes.as_chunks::<4>().0 {
            let (from_x, from_y, to_x, to_y) = span(corners);
            for cell_y in from_y..=to_y {
                for cell_x in from_x..=to_x {
                    starts[cell_y * columns + cell_x + 1] += 1;
                }
            }
        }
        for cell in 0..columns * rows {
            starts[cell + 1] += starts[cell];
        }
        let mut ids = vec![0_u32; starts[columns * rows] as usize];
        let mut cursors = starts[..columns * rows].to_vec();
        for (index, corners) in boxes.as_chunks::<4>().0.iter().enumerate() {
            let (from_x, from_y, to_x, to_y) = span(corners);
            for cell_y in from_y..=to_y {
                for cell_x in from_x..=to_x {
                    let cell = cell_y * columns + cell_x;
                    ids[cursors[cell] as usize] = index as u32;
                    cursors[cell] += 1;
                }
            }
        }
        Self {
            cell_size,
            origin_x,
            origin_y,
            columns,
            rows,
            starts,
            boxes: ids,
        }
    }

    // Each box touching the window, exactly once.
    fn for_each_box_in(
        &self,
        boxes: &[f64],
        [min_x, min_y, max_x, max_y]: [f64; 4],
        mut visit: impl FnMut(usize),
    ) {
        if self.columns == 0 {
            return;
        }
        let cell = |value: f64, origin: f64| ((value - origin) / self.cell_size).floor();
        let last_column = (self.columns - 1) as f64;
        let last_row = (self.rows - 1) as f64;
        let from_x = cell(min_x, self.origin_x).max(0.0);
        let from_y = cell(min_y, self.origin_y).max(0.0);
        let to_x = cell(max_x, self.origin_x).min(last_column);
        let to_y = cell(max_y, self.origin_y).min(last_row);
        if from_x > to_x || from_y > to_y {
            return;
        }
        let (from_x, from_y, to_x, to_y) = (
            from_x as usize,
            from_y as usize,
            to_x as usize,
            to_y as usize,
        );
        for cell_y in from_y..=to_y {
            for cell_x in from_x..=to_x {
                let index = cell_y * self.columns + cell_x;
                for &id in &self.boxes[self.starts[index] as usize..self.starts[index + 1] as usize]
                {
                    let corners = &boxes[id as usize * 4..id as usize * 4 + 4];
                    // A box sits in every cell it spans, so visit it only from the first one this window reaches.
                    let first_x = (cell(corners[0], self.origin_x).max(0.0) as usize).max(from_x);
                    let first_y = (cell(corners[1], self.origin_y).max(0.0) as usize).max(from_y);
                    if cell_x != first_x || cell_y != first_y {
                        continue;
                    }
                    if corners[2] >= min_x
                        && corners[0] <= max_x
                        && corners[3] >= min_y
                        && corners[1] <= max_y
                    {
                        visit(id as usize);
                    }
                }
            }
        }
    }
}

// A piece of one edge in zoom-0 world pixels; `head` and `tail` are the nodes it may be joined
// through, -1 for none.
pub(crate) struct Piece {
    pub(crate) xs: Vec<f64>,
    pub(crate) ys: Vec<f64>,
    pub(crate) head: i64,
    pub(crate) tail: i64,
    pub(crate) head_on_node: bool,
    pub(crate) tail_on_node: bool,
}

pub(crate) struct Chain {
    // (piece, reversed) in order.
    steps: Vec<(usize, bool)>,
    closed: bool,
}

// More than two ends meet at the node, so no single line runs through it.
const FORK: i64 = -2;

// Pieces chained end to end through the nodes they share: `web/src/tiles/chain.ts`.
pub(crate) fn chain_pieces(pieces: &[Piece]) -> Vec<Chain> {
    // An end is `piece * 2`, plus one for the tail.
    let mut first: HashMap<i64, i64> = HashMap::new();
    let mut second: HashMap<i64, i64> = HashMap::new();
    for (index, piece) in pieces.iter().enumerate() {
        let index = index as i64;
        for (node, end) in [(piece.head, index * 2), (piece.tail, index * 2 + 1)] {
            if node < 0 {
                continue;
            }
            if let std::collections::hash_map::Entry::Vacant(slot) = first.entry(node) {
                slot.insert(end);
            } else {
                let joined = if second.contains_key(&node) {
                    FORK
                } else {
                    end
                };
                second.insert(node, joined);
            }
        }
    }
    let neighbor = |piece: usize, node: i64| -> Option<usize> {
        let other = *second.get(&node)?;
        if other == FORK {
            return None;
        }
        let one = first[&node];
        if one >> 1 == other >> 1 {
            None
        } else if one >> 1 == piece as i64 {
            Some((other >> 1) as usize)
        } else {
            Some((one >> 1) as usize)
        }
    };
    let mut taken = vec![false; pieces.len()];
    let follow = |taken: &mut Vec<bool>, piece: usize, node: i64| -> Chain {
        let mut steps = Vec::new();
        let (mut current, mut exit) = (piece, node);
        loop {
            let next = if exit < 0 {
                None
            } else {
                neighbor(current, exit)
            };
            let Some(next) = next else {
                return Chain {
                    steps,
                    closed: false,
                };
            };
            if taken[next] {
                return Chain {
                    steps,
                    closed: true,
                };
            }
            taken[next] = true;
            let forward = pieces[next].head == exit;
            steps.push((next, !forward));
            exit = if forward {
                pieces[next].tail
            } else {
                pieces[next].head
            };
            current = next;
        }
    };
    let mut chains = Vec::new();
    for index in 0..pieces.len() {
        if taken[index] {
            continue;
        }
        taken[index] = true;
        let before = follow(&mut taken, index, pieces[index].head);
        let after = follow(&mut taken, index, pieces[index].tail);
        let mut steps: Vec<(usize, bool)> = before
            .steps
            .iter()
            .rev()
            .map(|&(step, reversed)| (step, !reversed))
            .collect();
        steps.push((index, false));
        steps.extend(after.steps);
        chains.push(Chain {
            steps,
            closed: before.closed || after.closed,
        });
    }
    chains
}

/// One cell's strokes: chained polylines in zoom-0 world pixels from an origin, at single
/// precision, indexed by a grid of their boxes (`web/src/tiles/path-strokes.ts`).
#[derive(Debug)]
pub(crate) struct PathStrokes {
    origin_x: f64,
    origin_y: f64,
    points: Vec<f32>,
    starts: Vec<u32>,
    caps: Vec<u8>,
    boxes: Vec<f64>,
    grid: BoxGrid,
}

impl PathStrokes {
    pub(crate) fn empty() -> Self {
        Self {
            origin_x: 0.0,
            origin_y: 0.0,
            points: Vec::new(),
            starts: vec![0],
            caps: Vec::new(),
            boxes: Vec::new(),
            grid: BoxGrid::empty(),
        }
    }

    // Pieces chained through their nodes meet on the node's own coordinate, so a corner is one vertex.
    pub(crate) fn pack(pieces: &[Piece], chains: &[Chain], cell_size: f64) -> Self {
        let origin_x = pieces.first().map_or(0.0, |piece| piece.xs[0]);
        let origin_y = pieces.first().map_or(0.0, |piece| piece.ys[0]);
        let mut points: Vec<f32> = Vec::new();
        let mut starts = vec![0_u32];
        let mut caps = Vec::with_capacity(chains.len());
        let mut boxes = Vec::with_capacity(chains.len() * 4);
        for Chain { steps, closed } in chains {
            let from = points.len() / 2;
            for &(index, reversed) in steps {
                let Piece { xs, ys, .. } = &pieces[index];
                // The first vertex of a later piece is the node the one before it ended on.
                let skip = usize::from(points.len() / 2 != from);
                for step in skip..xs.len() {
                    let vertex = if reversed { xs.len() - 1 - step } else { step };
                    points.push((xs[vertex] - origin_x) as f32);
                    points.push((ys[vertex] - origin_y) as f32);
                }
            }
            // The stroke closes a ring itself.
            if *closed && points.len() / 2 - from > 1 {
                points.truncate(points.len() - 2);
            }
            let end = points.len() / 2;
            let (head, head_reversed) = steps[0];
            let (tail, tail_reversed) = steps[steps.len() - 1];
            let head_on_node = if head_reversed {
                pieces[head].tail_on_node
            } else {
                pieces[head].head_on_node
            };
            let tail_on_node = if tail_reversed {
                pieces[tail].head_on_node
            } else {
                pieces[tail].tail_on_node
            };
            caps.push(if *closed {
                CLOSED
            } else {
                (if head_on_node { HEAD_ROUND } else { 0 })
                    | (if tail_on_node { TAIL_ROUND } else { 0 })
            });
            let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
            let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
            for vertex in from..end {
                let (x, y) = (
                    f64::from(points[vertex * 2]),
                    f64::from(points[vertex * 2 + 1]),
                );
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
            // Stored at single precision, as the web's Float32Array holds them.
            boxes.extend([min_x, min_y, max_x, max_y].map(|corner| f64::from(corner as f32)));
            starts.push(end as u32);
        }
        let grid = BoxGrid::new(&boxes, cell_size);
        Self {
            origin_x,
            origin_y,
            points,
            starts,
            caps,
            boxes,
            grid,
        }
    }

    // The lines reaching `tile`, `width` px of line included, in tile units; a ring repeats its
    // first point to close, and a line is a new feature at each stroke.
    pub(crate) fn trace(&self, tile: TileId, width: f64, lines: &mut Vec<Vec<[i32; 2]>>) {
        let scale = 2_f64.powi(tile.z as i32);
        let margin = width / 2.0 / scale;
        let left = (f64::from(tile.x) * TILE_PIXELS) / scale - self.origin_x - margin;
        let top = (f64::from(tile.y) * TILE_PIXELS) / scale - self.origin_y - margin;
        let span = TILE_PIXELS / scale + 2.0 * margin;
        let shift_x = self.origin_x * scale - f64::from(tile.x) * TILE_PIXELS;
        let shift_y = self.origin_y * scale - f64::from(tile.y) * TILE_PIXELS;
        let units = f64::from(VECTOR_EXTENT) / TILE_PIXELS;
        self.grid.for_each_box_in(
            &self.boxes,
            [left, top, left + span, top + span],
            |stroke| {
                let mut line: Vec<[i32; 2]> = Vec::new();
                for vertex in self.starts[stroke] as usize..self.starts[stroke + 1] as usize {
                    let x = f64::from(self.points[vertex * 2]) * scale + shift_x;
                    let y = f64::from(self.points[vertex * 2 + 1]) * scale + shift_y;
                    let point = [js_round(x * units) as i32, js_round(y * units) as i32];
                    if line.last() != Some(&point) {
                        line.push(point);
                    }
                }
                if self.caps[stroke] & CLOSED != 0 && !line.is_empty() {
                    line.push(line[0]);
                }
                lines.push(line);
            },
        );
    }
}

// Every covered edge's box in the graph's quantized units, gridded.
struct EdgeIndex {
    boxes: Vec<f64>,
    grid: BoxGrid,
    // The most cells past its first that any box reaches east and north.
    span_columns: i64,
    span_rows: i64,
}

/// A region's tree cover lines, cut a grid cell at a time as tiles first reach each, the last
/// thousand cells kept.
pub struct TreeCover {
    runs: CanopyRuns,
    index: EdgeIndex,
    // Zoom-0 world pixels per stroke grid cell, sized at the region's middle latitude.
    stroke_cell: f64,
    cells: HashMap<usize, Arc<PathStrokes>>,
    recency: VecDeque<usize>,
}

impl std::fmt::Debug for TreeCover {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TreeCover")
            .field("covered_edges", &self.runs.edges.len())
            .field("cells_kept", &self.cells.len())
            .finish()
    }
}

/// Zoom-0 world pixels per stroke grid cell, sized at `center_lat` as the web sizes it at its
/// active city's center.
pub(crate) fn stroke_cell(center_lat: f64) -> f64 {
    let cos_lat = libm::cos((center_lat * std::f64::consts::PI) / 180.0);
    TARGET_CELL_METERS * (TILE_PIXELS / (EARTH_CIRCUMFERENCE_METERS * cos_lat))
}

/// Encodes tree cover lines (from [`TreeCover::features`]) as one vector tile, in the `strokes`
/// layer.
pub fn encode_tree_cover(features: &[TileFeature]) -> Vec<u8> {
    encode_vector_tile(&[(STROKES_SOURCE_LAYER, features)])
}

/// The widest a tree cover line reaches on the ground, in px at the lines' level: the margin a
/// tile takes strokes from.
pub fn tree_cover_reach() -> f64 {
    let handoff_width =
        street_width(STROKE_MIN_ZOOM) / libm::pow(2.0, STROKE_MIN_ZOOM - STROKE_HANDOFF_ZOOM);
    handoff_width * libm::pow(2.0, f64::from(TREE_COVER_LEVEL) - STROKE_HANDOFF_ZOOM)
}

impl TreeCover {
    /// Indexes `runs` along `graph`, whose region's middle latitude is `center_lat` (it sizes the
    /// stroke grid, as the web's active city does). Runs sampled along another graph draw nothing.
    pub fn new(graph: &Graph, runs: CanopyRuns, center_lat: f64) -> Self {
        let index = if runs.same_graph(graph) {
            Self::index_edges(graph, &runs)
        } else {
            EdgeIndex {
                boxes: Vec::new(),
                grid: BoxGrid::empty(),
                span_columns: 0,
                span_rows: 0,
            }
        };
        Self {
            runs,
            index,
            stroke_cell: stroke_cell(center_lat),
            cells: HashMap::new(),
            recency: VecDeque::new(),
        }
    }

    fn index_edges(graph: &Graph, runs: &CanopyRuns) -> EdgeIndex {
        let mut boxes = Vec::with_capacity(runs.edges.len() * 4);
        let (mut xs, mut ys) = (Vec::new(), Vec::new());
        for &edge in &runs.edges {
            graph.quantized_vertices(edge as usize, &mut xs, &mut ys);
            let fold = |values: &[f64]| {
                values
                    .iter()
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), &value| {
                        (low.min(value), high.max(value))
                    })
            };
            let (west, east) = fold(&xs);
            let (south, north) = fold(&ys);
            boxes.extend([west, south, east, north]);
        }
        let (_, _, scale) = graph.quantization();
        let cell_size = CELL_DEGREES / scale;
        let grid = BoxGrid::new(&boxes, cell_size);
        let cells = |from: f64, to: f64| {
            (to / cell_size).floor() as i64 - (from / cell_size).floor() as i64
        };
        let mut span_columns = 0;
        let mut span_rows = 0;
        for corners in boxes.as_chunks::<4>().0 {
            span_columns = span_columns.max(cells(
                corners[0] - grid.origin_x,
                corners[2] - grid.origin_x,
            ));
            span_rows = span_rows.max(cells(
                corners[1] - grid.origin_y,
                corners[3] - grid.origin_y,
            ));
        }
        EdgeIndex {
            boxes,
            grid,
            span_columns,
            span_rows,
        }
    }

    // The cell holding a box's south-west corner, the one cell whose strokes draw it.
    fn owner_cell(&self, record: usize) -> usize {
        let EdgeIndex { boxes, grid, .. } = &self.index;
        let column = ((boxes[record * 4] - grid.origin_x) / grid.cell_size).floor() as usize;
        let row = ((boxes[record * 4 + 1] - grid.origin_y) / grid.cell_size).floor() as usize;
        row * grid.columns + column
    }

    // A stretch is a share of its edge's length as the tiler measured it: east-west scaled by
    // the cosine of the graph's origin latitude.
    fn cut_cell(&self, graph: &Graph, cell: usize) -> PathStrokes {
        let grid = &self.index.grid;
        let (origin_lng, origin_lat, scale) = graph.quantization();
        let east_scale = libm::cos((origin_lat * std::f64::consts::PI) / 180.0);
        let mut pieces = Vec::new();
        let (mut xs, mut ys) = (Vec::new(), Vec::new());
        let mut along = Vec::new();
        for &record in &grid.boxes[grid.starts[cell] as usize..grid.starts[cell + 1] as usize] {
            let record = record as usize;
            // Cut once, so an edge in two cells is not drawn twice.
            if self.owner_cell(record) != cell {
                continue;
            }
            let stretches = self.runs.stretches(record);
            if stretches.is_empty() {
                continue;
            }
            let edge = self.runs.edges[record] as usize;
            graph.quantized_vertices(edge, &mut xs, &mut ys);
            let vertices = xs.len();
            // One stored vertex is no line; the web would cut it to NaN.
            if vertices < 2 {
                continue;
            }
            along.clear();
            for vertex in 0..vertices {
                along.push(if vertex == 0 {
                    0.0
                } else {
                    along[vertex - 1]
                        + js_hypot(
                            (xs[vertex] - xs[vertex - 1]) * east_scale,
                            ys[vertex] - ys[vertex - 1],
                        )
                });
            }
            for vertex in 0..vertices {
                xs[vertex] = project_x(origin_lng + xs[vertex] * scale, 0);
                ys[vertex] = project_y(origin_lat + ys[vertex] * scale, 0);
            }
            let total = along[vertices - 1];
            for (start, end) in stretches {
                let mut piece_xs = Vec::new();
                let mut piece_ys = Vec::new();
                // The point `distance` along, between the vertices either side of it.
                let cut = |distance: f64, piece_xs: &mut Vec<f64>, piece_ys: &mut Vec<f64>| {
                    let mut vertex = 1;
                    while vertex < vertices - 1 && along[vertex] < distance {
                        vertex += 1;
                    }
                    let span = along[vertex] - along[vertex - 1];
                    let share = if span > 0.0 {
                        (distance - along[vertex - 1]) / span
                    } else {
                        0.0
                    };
                    piece_xs.push(xs[vertex - 1] + share * (xs[vertex] - xs[vertex - 1]));
                    piece_ys.push(ys[vertex - 1] + share * (ys[vertex] - ys[vertex - 1]));
                };
                cut(start * total, &mut piece_xs, &mut piece_ys);
                for vertex in 1..vertices.saturating_sub(1) {
                    if along[vertex] > start * total && along[vertex] < end * total {
                        piece_xs.push(xs[vertex]);
                        piece_ys.push(ys[vertex]);
                    }
                }
                cut(end * total, &mut piece_xs, &mut piece_ys);
                pieces.push(Piece {
                    xs: piece_xs,
                    ys: piece_ys,
                    head: if start == 0.0 {
                        graph.node_a(edge) as i64
                    } else {
                        -1
                    },
                    tail: if end == 1.0 {
                        graph.node_b(edge) as i64
                    } else {
                        -1
                    },
                    head_on_node: start == 0.0,
                    tail_on_node: end == 1.0,
                });
            }
        }
        if pieces.is_empty() {
            PathStrokes::empty()
        } else {
            PathStrokes::pack(&pieces, &chain_pieces(&pieces), self.stroke_cell)
        }
    }

    // The tile's window in quantized units, grown by the line's half width, as the cells it
    // reaches row by row; back west and south by the widest box, since an edge is drawn from the
    // cell of its south-west corner.
    fn cells_reaching(&self, graph: &Graph, tile: TileId, width: f64) -> Vec<usize> {
        let grid = &self.index.grid;
        if grid.columns == 0 {
            return Vec::new();
        }
        let (origin_lng, origin_lat, scale) = graph.quantization();
        let margin = (width / 2.0 * 360.0) / (TILE_PIXELS * 2_f64.powi(tile.z as i32));
        let west = unproject_lng(f64::from(tile.x) * TILE_PIXELS, tile.z);
        let north = unproject_lat(f64::from(tile.y) * TILE_PIXELS, tile.z);
        let east = unproject_lng(f64::from(tile.x + 1) * TILE_PIXELS, tile.z);
        let south = unproject_lat(f64::from(tile.y + 1) * TILE_PIXELS, tile.z);
        let column = |lng: f64| {
            (((lng - origin_lng) / scale - grid.origin_x) / grid.cell_size).floor() as i64
        };
        let row = |lat: f64| {
            (((lat - origin_lat) / scale - grid.origin_y) / grid.cell_size).floor() as i64
        };
        let from_x = (column(west - margin) - self.index.span_columns).max(0);
        let to_x = column(east + margin).min(grid.columns as i64 - 1);
        let from_y = (row(south - margin) - self.index.span_rows).max(0);
        let to_y = row(north + margin).min(grid.rows as i64 - 1);
        let mut cells = Vec::new();
        for cell_y in from_y..=to_y {
            for cell_x in from_x..=to_x {
                let cell = cell_y as usize * grid.columns + cell_x as usize;
                if grid.starts[cell + 1] > grid.starts[cell] {
                    cells.push(cell);
                }
            }
        }
        cells
    }

    fn strokes(&mut self, graph: &Graph, cell: usize) -> Arc<PathStrokes> {
        if let Some(held) = self.cells.get(&cell) {
            let held = held.clone();
            self.recency.retain(|&kept| kept != cell);
            self.recency.push_back(cell);
            return held;
        }
        let strokes = Arc::new(self.cut_cell(graph, cell));
        if self.cells.len() >= CELL_CACHE_LIMIT
            && let Some(oldest) = self.recency.pop_front()
        {
            self.cells.remove(&oldest);
        }
        self.cells.insert(cell, strokes.clone());
        self.recency.push_back(cell);
        strokes
    }

    /// One tile's tree cover lines, untagged, cutting any cell it reaches that is not yet cut.
    /// `graph` must be the one these runs were indexed along.
    pub fn features(&mut self, graph: &Graph, tile: TileId) -> Vec<TileFeature> {
        let reach = tree_cover_reach();
        let mut lines = Vec::new();
        for cell in self.cells_reaching(graph, tile, reach) {
            self.strokes(graph, cell).trace(tile, reach, &mut lines);
        }
        // A line too short to leave its first unit has nothing to draw.
        lines
            .into_iter()
            .filter(|line| line.len() > 1)
            .map(|line| TileFeature::Line {
                line,
                tags: Vec::new(),
            })
            .collect()
    }

    /// How many covered edges the runs hold.
    pub fn covered_edges(&self) -> usize {
        self.runs.edges.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ended(head: i64, tail: i64) -> Piece {
        Piece {
            xs: vec![0.0, 1.0],
            ys: vec![0.0, 1.0],
            head,
            tail,
            head_on_node: head >= 0,
            tail_on_node: tail >= 0,
        }
    }

    #[test]
    fn pieces_chain_through_shared_nodes_and_stop_at_forks() {
        // 0: 1→2, 1: 3→2 (reversed into the chain), 2: 3→4; node 5 has three ends.
        let pieces = [
            ended(1, 2),
            ended(3, 2),
            ended(3, 4),
            ended(5, 6),
            ended(5, 7),
            ended(5, 8),
        ];
        let chains = chain_pieces(&pieces);
        assert_eq!(chains[0].steps, vec![(0, false), (1, true), (2, false)]);
        assert!(!chains[0].closed);
        assert_eq!(chains.len(), 4);
        // A ring closes.
        let ring = [ended(1, 2), ended(2, 3), ended(3, 1)];
        let chains = chain_pieces(&ring);
        assert_eq!(chains.len(), 1);
        assert!(chains[0].closed);
        assert_eq!(chains[0].steps.len(), 3);
    }

    #[test]
    fn a_grid_visits_each_box_once() {
        let boxes = [0.0, 0.0, 2.5, 0.5, 1.5, 1.5, 1.7, 1.7, 5.0, 5.0, 6.0, 6.0];
        let grid = BoxGrid::new(&boxes, 1.0);
        assert_eq!((grid.columns, grid.rows), (7, 7));
        let mut seen = Vec::new();
        grid.for_each_box_in(&boxes, [0.0, 0.0, 3.0, 3.0], |id| seen.push(id));
        assert_eq!(seen, vec![0, 1]);
    }

    #[test]
    fn a_short_runs_file_is_refused() {
        assert!(CanopyRuns::decode(b"CRUN".to_vec()).is_err());
        let mut header = vec![0_u8; HEADER_BYTES];
        header[..4].copy_from_slice(MAGIC);
        header[4..6].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
        header[6..8].copy_from_slice(&(HEADER_BYTES as u16).to_le_bytes());
        header[8..12].copy_from_slice(&10_u32.to_le_bytes());
        let empty = CanopyRuns::decode(header.clone()).expect("an empty file");
        assert_eq!(empty.edges.len(), 0);
        header[12..16].copy_from_slice(&1_u32.to_le_bytes());
        assert!(CanopyRuns::decode(header).is_err());
    }
}
