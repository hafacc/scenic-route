//! The pollen-edges pass: each walking edge's mean of every pollen slot along it, sampled from the
//! pollen field's z14 tiles, so the router charges exactly what the map shows.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rayon::prelude::*;

use crate::Fallible;
use crate::geometry::METERS_PER_DEGREE_LAT;
use crate::manifest::City;
use crate::pollen_field::{
    FULL_COVER, FULL_DENSITY, LAYERS, POLLEN_MAX_ZOOM, SLOTS, SLOTS_PER_TILE, decode_layer,
    dequantize, quantize,
};
use crate::raster::{TILE_SIZE, encode_webp_lossless, lat_to_pixel_y, lng_to_pixel_x};

const MAGIC: &[u8; 4] = b"GRPH";
const GRAPH_VERSION: u16 = 13;
const HEADER_BYTES: usize = 640;
const DIRECTORY_AT: usize = 64;
const DIRECTORY_ENTRY_BYTES: usize = 12;
const NO_GEOMETRY: u32 = u32::MAX;
// Edge kind is bits 0-2 of the kind+side byte; 0..3 walk (sidewalk, crossing, link, path).
const KIND_MASK: u8 = 0x7;
const LAST_WALK_KIND: u8 = 3;
const TUNNEL_FLAG: u8 = 0x10;

/// Along an edge, one sample per this many meters.
const SAMPLE_METERS: f64 = 5.0;
/// An edge whose rebuilt length is off by more than this share counts against the reader.
const LENGTH_TOLERANCE: f64 = 0.02;
/// The share of straight walking edges allowed off before the reader is taken to be wrong.
const LENGTH_FAILURES: f64 = 0.001;
// Below this an edge's length is noise, so it never counts against the check.
const MIN_CHECKED_METERS: f64 = 1.0;

const ROW_MAGIC: &[u8; 4] = b"PLNE";
const ROW_VERSION: u16 = 1;
/// One row: the round core alone.
const ROWS: u8 = 1;
const UNNAMED_SLOT: usize = 11;

pub struct Args {
    pub graph: PathBuf,
    pub tiles: PathBuf,
    pub out: PathBuf,
}

/// The few GRPH v13 columns the pass reads, each edge's polyline rebuilt from them.
pub(crate) struct Graph {
    origin_lng: f64,
    origin_lat: f64,
    scale: f64,
    node_qx: Vec<i32>,
    node_qy: Vec<i32>,
    edge_a: Vec<u32>,
    edge_b: Vec<u32>,
    edge_length: Vec<f32>,
    geom_offset: Vec<u32>,
    geom_count: Vec<u16>,
    kind_side: Vec<u8>,
    flags: Vec<u8>,
    geometry: Vec<u8>,
}

/// The FNV-1a 32 tag a GRPH directory entry carries for its column.
fn column_tag(name: &str) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in name.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
}

fn f64_at(bytes: &[u8], at: usize) -> f64 {
    f64::from_le_bytes(bytes[at..at + 8].try_into().expect("eight bytes"))
}

/// The section with `name`'s tag, checked to hold `count` elements of `width` bytes when given.
fn section<'a>(bytes: &'a [u8], name: &str, expect: Option<usize>) -> Fallible<&'a [u8]> {
    let sections = u32_at(bytes, 44) as usize;
    let tag = column_tag(name);
    for index in 0..sections {
        let at = DIRECTORY_AT + DIRECTORY_ENTRY_BYTES * index;
        if u32_at(bytes, at + 8) != tag {
            continue;
        }
        let offset = u32_at(bytes, at) as usize;
        let length = u32_at(bytes, at + 4) as usize;
        if offset + length > bytes.len() {
            return Err(format!("graph section {name} runs past the file").into());
        }
        if let Some(expect) = expect
            && expect != length
        {
            return Err(format!("graph section {name}: {length} bytes, not {expect}").into());
        }
        return Ok(&bytes[offset..offset + length]);
    }
    Err(format!("the graph has no {name} section").into())
}

fn column<T, const WIDTH: usize>(
    bytes: &[u8],
    name: &str,
    count: usize,
    read: fn([u8; WIDTH]) -> T,
) -> Fallible<Vec<T>> {
    Ok(section(bytes, name, Some(count * WIDTH))?
        .as_chunks::<WIDTH>()
        .0
        .iter()
        .map(|chunk| read(*chunk))
        .collect())
}

/// Reads the columns the pass needs out of a GRPH v13 file's bytes.
pub(crate) fn parse_graph(bytes: &[u8]) -> Fallible<Graph> {
    if bytes.len() < HEADER_BYTES || &bytes[..4] != MAGIC {
        return Err("not a routing graph".into());
    }
    if u16_at(bytes, 4) != GRAPH_VERSION || u16_at(bytes, 6) as usize != HEADER_BYTES {
        return Err(format!("not a v{GRAPH_VERSION} routing graph").into());
    }
    let nodes = u32_at(bytes, 8) as usize;
    let edges = u32_at(bytes, 12) as usize;
    Ok(Graph {
        origin_lng: f64_at(bytes, 16),
        origin_lat: f64_at(bytes, 24),
        scale: f64_at(bytes, 32),
        node_qx: column(bytes, "nodeQx", nodes, i32::from_le_bytes)?,
        node_qy: column(bytes, "nodeQy", nodes, i32::from_le_bytes)?,
        edge_a: column(bytes, "edgeNodeA", edges, u32::from_le_bytes)?,
        edge_b: column(bytes, "edgeNodeB", edges, u32::from_le_bytes)?,
        edge_length: column(bytes, "edgeLength", edges, f32::from_le_bytes)?,
        geom_offset: column(bytes, "edgeGeomOffset", edges, u32::from_le_bytes)?,
        geom_count: column(bytes, "edgeGeomCount", edges, u16::from_le_bytes)?,
        kind_side: column(bytes, "edgeKindSide", edges, u8::from_le_bytes)?,
        flags: column(bytes, "edgeFlags", edges, u8::from_le_bytes)?,
        geometry: section(bytes, "geometry", None)?.to_vec(),
    })
}

/// A zigzag LEB128 varint, as the tiler writes it.
fn read_varint(bytes: &[u8], cursor: &mut usize) -> Fallible<i64> {
    let mut value: u64 = 0;
    let mut shift = 0;
    loop {
        let byte = *bytes
            .get(*cursor)
            .ok_or("a geometry varint runs past the blob")?;
        *cursor += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            break;
        }
        shift += 7;
        if shift > 63 {
            return Err("an overlong geometry varint".into());
        }
    }
    Ok((value >> 1) as i64 ^ -((value & 1) as i64))
}

impl Graph {
    fn edge_count(&self) -> usize {
        self.edge_a.len()
    }

    /// Whether the edge is walked in the open: not a ride, ferry, station edge or tunnel.
    fn sampled(&self, edge: usize) -> bool {
        self.kind_side[edge] & KIND_MASK <= LAST_WALK_KIND && self.flags[edge] & TUNNEL_FLAG == 0
    }

    /// The edge's polyline in degrees (lng, lat), as the client's edgePath rebuilds it.
    fn polyline(&self, edge: usize) -> Fallible<Vec<(f64, f64)>> {
        let to_degrees = |qx: i64, qy: i64| {
            (
                self.origin_lng + qx as f64 * self.scale,
                self.origin_lat + qy as f64 * self.scale,
            )
        };
        if self.geom_offset[edge] == NO_GEOMETRY {
            let (node_a, node_b) = (self.edge_a[edge] as usize, self.edge_b[edge] as usize);
            Ok(vec![
                to_degrees(
                    i64::from(self.node_qx[node_a]),
                    i64::from(self.node_qy[node_a]),
                ),
                to_degrees(
                    i64::from(self.node_qx[node_b]),
                    i64::from(self.node_qy[node_b]),
                ),
            ])
        } else {
            let mut cursor = self.geom_offset[edge] as usize;
            let (mut qx, mut qy) = (0i64, 0i64);
            (0..self.geom_count[edge])
                .map(|_| {
                    qx += read_varint(&self.geometry, &mut cursor)?;
                    qy += read_varint(&self.geometry, &mut cursor)?;
                    Ok(to_degrees(qx, qy))
                })
                .collect()
        }
    }
}

/// A segment's length in meters, on the local tangent plane at its middle.
fn segment_meters((lng0, lat0): (f64, f64), (lng1, lat1): (f64, f64)) -> f64 {
    let middle = ((lat0 + lat1) / 2.0).to_radians();
    let east = (lng1 - lng0) * METERS_PER_DEGREE_LAT * middle.cos();
    let north = (lat1 - lat0) * METERS_PER_DEGREE_LAT;
    east.hypot(north)
}

/// Points spaced along the polyline at the middles of equal parts no longer than SAMPLE_METERS.
fn samples(line: &[(f64, f64)]) -> (Vec<(f64, f64)>, f64) {
    let lengths: Vec<f64> = line
        .windows(2)
        .map(|pair| segment_meters(pair[0], pair[1]))
        .collect();
    let total: f64 = lengths.iter().sum();
    let parts = ((total / SAMPLE_METERS).ceil() as usize).max(1);
    let mut points = Vec::with_capacity(parts);
    let mut segment = 0;
    let mut before = 0.0;
    for part in 0..parts {
        let along = total * (part as f64 + 0.5) / parts as f64;
        while segment + 1 < lengths.len() && before + lengths[segment] < along {
            before += lengths[segment];
            segment += 1;
        }
        let point = match lengths.get(segment) {
            Some(&length) if length > 0.0 => {
                let fraction = ((along - before) / length).clamp(0.0, 1.0);
                let ((lng0, lat0), (lng1, lat1)) = (line[segment], line[segment + 1]);
                (
                    lng0 + (lng1 - lng0) * fraction,
                    lat0 + (lat1 - lat0) * fraction,
                )
            }
            _ => line[segment.min(line.len() - 1)],
        };
        points.push(point);
    }
    (points, total)
}

/// One tile's three slots' bytes, pixel by pixel.
type LayerPixels = Vec<[u8; SLOTS_PER_TILE]>;
/// An edge's sample points as global z14 pixel positions; None for an edge charged nothing.
type EdgePoints = Option<Vec<(f64, f64)>>;

/// One layer's decoded z14 tiles, keyed by (x, y); a missing or blank tile reads zero.
struct Mosaic {
    tiles: HashMap<(u32, u32), LayerPixels>,
}

impl Mosaic {
    fn read(directory: &Path, positions: &[(u32, u32)], blank: &[u8]) -> Fallible<Mosaic> {
        let decoded: Vec<((u32, u32), Option<LayerPixels>)> = positions
            .par_iter()
            .map(|&(tile_x, tile_y)| {
                let path = directory
                    .join(POLLEN_MAX_ZOOM.to_string())
                    .join(tile_x.to_string())
                    .join(format!("{tile_y}.webp"));
                Ok(((tile_x, tile_y), decode_layer(&path, blank)?))
            })
            .collect::<Fallible<_>>()?;
        Ok(Mosaic {
            tiles: decoded
                .into_iter()
                .filter_map(|(position, pixels)| pixels.map(|pixels| (position, pixels)))
                .collect(),
        })
    }

    /// The three channels' bytes at global z14 pixel (px, py).
    fn pixel(&self, px: i64, py: i64) -> [u8; SLOTS_PER_TILE] {
        if px < 0 || py < 0 {
            return [0; SLOTS_PER_TILE];
        }
        let size = TILE_SIZE as i64;
        let key = ((px / size) as u32, (py / size) as u32);
        match self.tiles.get(&key) {
            Some(pixels) => pixels[((py % size) * size + px % size) as usize],
            None => [0; SLOTS_PER_TILE],
        }
    }

    /// Bilinear linear values of the three slots at a global z14 pixel position.
    fn sample(
        &self,
        pixel_x: f64,
        pixel_y: f64,
        fulls: [f32; SLOTS_PER_TILE],
    ) -> [f64; SLOTS_PER_TILE] {
        let (fx, fy) = (pixel_x - 0.5, pixel_y - 0.5);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let mut value = [0.0; SLOTS_PER_TILE];
        for (dx, dy, weight) in [
            (0, 0, (1.0 - tx) * (1.0 - ty)),
            (1, 0, tx * (1.0 - ty)),
            (0, 1, (1.0 - tx) * ty),
            (1, 1, tx * ty),
        ] {
            let bytes = self.pixel(x0 as i64 + dx, y0 as i64 + dy);
            for channel in 0..SLOTS_PER_TILE {
                value[channel] += weight * f64::from(dequantize(bytes[channel], fulls[channel]));
            }
        }
        value
    }
}

/// A slot's full scale.
fn full_of(slot: usize) -> f32 {
    if slot == UNNAMED_SLOT {
        FULL_COVER
    } else {
        FULL_DENSITY
    }
}

/// The z14 positions the pollen field's ledger lists for this city.
fn ledger_positions(tiles: &Path, city: &str) -> Fallible<Vec<(u32, u32)>> {
    let ledger = tiles.join(format!(".files-{city}"));
    let text =
        fs::read_to_string(&ledger).map_err(|error| format!("{}: {error}", ledger.display()))?;
    let prefix = format!("0/{POLLEN_MAX_ZOOM}/");
    let mut positions: Vec<(u32, u32)> = text
        .lines()
        .filter_map(|line| line.strip_prefix(&prefix))
        .filter_map(|rest| {
            let (tile_x, tile_y) = rest.strip_suffix(".webp")?.split_once('/')?;
            Some((tile_x.parse().ok()?, tile_y.parse().ok()?))
        })
        .collect();
    positions.sort_unstable();
    Ok(positions)
}

/// One edge's samples and how its rebuilt length compared with the stored one.
struct Checked {
    points: EdgePoints,
    counted: bool,
    off: bool,
    straight: bool,
}

/// Every sampled edge's points as global z14 pixel positions; None for an edge charged nothing.
fn edge_points(graph: &Graph) -> Fallible<Vec<EdgePoints>> {
    let checked: Vec<Checked> = (0..graph.edge_count())
        .into_par_iter()
        .map(|edge| {
            if !graph.sampled(edge) {
                return Ok(Checked {
                    points: None,
                    counted: false,
                    off: false,
                    straight: false,
                });
            }
            let line = graph.polyline(edge)?;
            let (points, total) = samples(&line);
            let length = f64::from(graph.edge_length[edge]);
            let counted = length >= MIN_CHECKED_METERS;
            let off = counted && ((total - length) / length).abs() > LENGTH_TOLERANCE;
            let pixels = points
                .into_iter()
                .map(|(lng, lat)| {
                    (
                        lng_to_pixel_x(lng, POLLEN_MAX_ZOOM),
                        lat_to_pixel_y(lat, POLLEN_MAX_ZOOM),
                    )
                })
                .collect();
            Ok(Checked {
                points: Some(pixels),
                counted,
                off,
                straight: graph.geom_offset[edge] == NO_GEOMETRY,
            })
        })
        .collect::<Fallible<_>>()?;
    let tally = |straight: bool| {
        let edges = checked
            .iter()
            .filter(|edge| edge.counted && edge.straight == straight);
        let off = edges.clone().filter(|edge| edge.off).count();
        (off, edges.count())
    };
    let (straight_off, straight) = tally(true);
    let (shaped_off, shaped) = tally(false);
    // Only a straight edge must match: a shaped one's length is baked from geometry the file
    // does not carry (about 4% of NYC's differ, and the client's decoder rebuilds the same).
    if straight_off as f64 > LENGTH_FAILURES * straight.max(1) as f64 {
        return Err(format!(
            "{straight_off} of {straight} straight walking edges rebuild to a length off by more \
             than {}%; the GRPH reader is wrong",
            LENGTH_TOLERANCE * 100.0
        )
        .into());
    }
    eprintln!(
        "  lengths off by over {}%: {straight_off} of {straight} straight edges, {shaped_off} of \
         {shaped} shaped",
        LENGTH_TOLERANCE * 100.0
    );
    Ok(checked.into_iter().map(|edge| edge.points).collect())
}

/// One slot's file: the PLNE header then one byte per edge.
pub(crate) fn encode_row(slot: u8, row: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(12 + row.len());
    bytes.extend_from_slice(ROW_MAGIC);
    bytes.extend_from_slice(&ROW_VERSION.to_le_bytes());
    bytes.push(slot);
    bytes.push(ROWS);
    bytes.extend_from_slice(&(row.len() as u32).to_le_bytes());
    bytes.extend_from_slice(row);
    bytes
}

/// Writes one city's rows: `<slot>.bin` for each slot with a nonzero edge, and `index.json`.
pub fn run(args: &Args, city: &City) -> Fallible<()> {
    let started = Instant::now();
    let out = args.out.join(&city.id);
    fs::create_dir_all(&out)?;
    let graph_bytes =
        fs::read(&args.graph).map_err(|error| format!("{}: {error}", args.graph.display()))?;
    let graph = parse_graph(&graph_bytes)?;
    drop(graph_bytes);
    let edges = graph.edge_count();
    let points = edge_points(&graph)?;
    let sampled = points.iter().filter(|points| points.is_some()).count();
    eprintln!(
        "{}: {sampled} of {edges} edges to sample, read in {:.1}s",
        city.id,
        started.elapsed().as_secs_f64()
    );

    let positions = match ledger_positions(&args.tiles, &city.id) {
        Ok(positions) => positions,
        Err(error) => return Err(format!("{}: no pollen field: {error}", city.id).into()),
    };
    let blank = encode_webp_lossless(&[0, 0, 0, 255].repeat(TILE_SIZE * TILE_SIZE));
    let mut max_byte = [0u8; SLOTS];
    for layer in 0..LAYERS {
        let layer_started = Instant::now();
        let mosaic = Mosaic::read(&args.tiles.join(layer.to_string()), &positions, &blank)?;
        let first = layer * SLOTS_PER_TILE;
        let fulls: [f32; SLOTS_PER_TILE] = std::array::from_fn(|channel| full_of(first + channel));
        let rows: Vec<[u8; SLOTS_PER_TILE]> = points
            .par_iter()
            .map(|points| {
                let Some(points) = points else {
                    return [0; SLOTS_PER_TILE];
                };
                let mut sum = [0.0; SLOTS_PER_TILE];
                for &(pixel_x, pixel_y) in points {
                    let value = mosaic.sample(pixel_x, pixel_y, fulls);
                    for channel in 0..SLOTS_PER_TILE {
                        sum[channel] += value[channel];
                    }
                }
                std::array::from_fn(|channel| {
                    quantize((sum[channel] / points.len() as f64) as f32, fulls[channel])
                })
            })
            .collect();
        for channel in 0..SLOTS_PER_TILE {
            let slot = first + channel;
            let row: Vec<u8> = rows.iter().map(|bytes| bytes[channel]).collect();
            max_byte[slot] = row.iter().copied().max().unwrap_or(0);
            if max_byte[slot] == 0 {
                eprintln!("{}:   slot {slot}: all zero, no file", city.id);
                continue;
            }
            let bytes = encode_row(slot as u8, &row);
            fs::write(out.join(format!("{slot}.bin")), &bytes)?;
            eprintln!(
                "{}:   slot {slot}: max byte {}, {:.1} MiB raw",
                city.id,
                max_byte[slot],
                bytes.len() as f64 / 1024.0 / 1024.0
            );
        }
        eprintln!(
            "{}: layer {layer}: {} painted tiles sampled in {:.1}s",
            city.id,
            mosaic.tiles.len(),
            layer_started.elapsed().as_secs_f64()
        );
    }
    let index = serde_json::json!({
        "version": 1,
        "edgeCount": edges,
        "rows": ROWS,
        "full": FULL_DENSITY,
        "maxByte": max_byte,
    });
    fs::write(out.join("index.json"), format!("{index}\n"))?;
    eprintln!(
        "{}: pollen rows for {sampled} edges in {:.1}s",
        city.id,
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        Graph, HEADER_BYTES, Mosaic, column_tag, encode_row, parse_graph, read_varint, samples,
    };
    use crate::pollen_field::FULL_DENSITY;
    use std::collections::HashMap;

    fn zigzag(value: i64) -> Vec<u8> {
        let mut raw = ((value << 1) ^ (value >> 63)) as u64;
        let mut bytes = Vec::new();
        loop {
            let byte = (raw & 0x7f) as u8;
            raw >>= 7;
            if raw == 0 {
                bytes.push(byte);
                return bytes;
            }
            bytes.push(byte | 0x80);
        }
    }

    /// A two-node, two-edge GRPH v13 file: a straight sidewalk and a bent path with geometry.
    fn graph_bytes(reversed_directory: bool) -> Vec<u8> {
        let scale: f64 = 1e-6;
        let mut geometry = Vec::new();
        for value in [0i64, 0, 1000, 0, 0, 1000] {
            geometry.extend(zigzag(value));
        }
        let columns: Vec<(&str, Vec<u8>)> = vec![
            (
                "nodeQx",
                [0i32, 1000]
                    .iter()
                    .flat_map(|value| value.to_le_bytes())
                    .collect(),
            ),
            (
                "nodeQy",
                [0i32, 1000]
                    .iter()
                    .flat_map(|value| value.to_le_bytes())
                    .collect(),
            ),
            (
                "edgeNodeA",
                [0u32, 0]
                    .iter()
                    .flat_map(|value| value.to_le_bytes())
                    .collect(),
            ),
            (
                "edgeNodeB",
                [1u32, 1]
                    .iter()
                    .flat_map(|value| value.to_le_bytes())
                    .collect(),
            ),
            (
                "edgeLength",
                [157.4f32, 222.6]
                    .iter()
                    .flat_map(|value| value.to_le_bytes())
                    .collect(),
            ),
            (
                "edgeGeomOffset",
                [u32::MAX, 0]
                    .iter()
                    .flat_map(|value| value.to_le_bytes())
                    .collect(),
            ),
            (
                "edgeGeomCount",
                [0u16, 3]
                    .iter()
                    .flat_map(|value| value.to_le_bytes())
                    .collect(),
            ),
            ("edgeKindSide", vec![0, 3]),
            ("edgeFlags", vec![0, 0]),
            ("geometry", geometry),
        ];
        let mut bytes = vec![0u8; HEADER_BYTES];
        bytes[..4].copy_from_slice(b"GRPH");
        bytes[4..6].copy_from_slice(&13u16.to_le_bytes());
        bytes[6..8].copy_from_slice(&(HEADER_BYTES as u16).to_le_bytes());
        bytes[8..12].copy_from_slice(&2u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&2u32.to_le_bytes());
        bytes[16..24].copy_from_slice(&0f64.to_le_bytes());
        bytes[24..32].copy_from_slice(&0f64.to_le_bytes());
        bytes[32..40].copy_from_slice(&scale.to_le_bytes());
        bytes[44..48].copy_from_slice(&(columns.len() as u32).to_le_bytes());
        let order: Vec<usize> = if reversed_directory {
            (0..columns.len()).rev().collect()
        } else {
            (0..columns.len()).collect()
        };
        for (entry, &index) in order.iter().enumerate() {
            let (name, data) = &columns[index];
            let offset = bytes.len() as u32;
            let at = 64 + 12 * entry;
            bytes[at..at + 4].copy_from_slice(&offset.to_le_bytes());
            bytes[at + 4..at + 8].copy_from_slice(&(data.len() as u32).to_le_bytes());
            bytes[at + 8..at + 12].copy_from_slice(&column_tag(name).to_le_bytes());
            bytes.extend_from_slice(data);
        }
        bytes
    }

    #[test]
    fn the_reader_rebuilds_both_kinds_of_edge_whatever_the_directory_order() {
        for reversed in [false, true] {
            let graph: Graph = parse_graph(&graph_bytes(reversed)).expect("a graph");
            assert_eq!(
                graph.polyline(0).expect("a line"),
                vec![(0.0, 0.0), (0.001, 0.001)]
            );
            let bent = graph.polyline(1).expect("a line");
            assert_eq!(bent.len(), 3);
            assert!((bent[2].0 - 0.001).abs() < 1e-12 && (bent[2].1 - 0.001).abs() < 1e-12);
            let (_, total) = samples(&bent);
            assert!((total - 222.6).abs() / 222.6 < 0.01, "{total}");
        }
    }

    #[test]
    fn the_reader_refuses_another_version() {
        let mut bytes = graph_bytes(false);
        bytes[4..6].copy_from_slice(&12u16.to_le_bytes());
        assert!(parse_graph(&bytes).is_err());
    }

    #[test]
    fn varints_round_trip() {
        for value in [0i64, 1, -1, 63, -64, 1_000_000, -1_000_000] {
            let bytes = zigzag(value);
            let mut cursor = 0;
            assert_eq!(read_varint(&bytes, &mut cursor).expect("a varint"), value);
            assert_eq!(cursor, bytes.len());
        }
    }

    #[test]
    fn samples_sit_no_more_than_five_meters_apart() {
        let line = vec![(0.0, 0.0), (0.0, 0.0002)];
        let (points, total) = samples(&line);
        assert_eq!(points.len(), (total / 5.0).ceil() as usize);
    }

    #[test]
    fn a_uniform_field_samples_to_its_own_byte() {
        let mut tiles = HashMap::new();
        tiles.insert((0, 0), vec![[100u8, 0, 255]; 256 * 256]);
        let mosaic = Mosaic { tiles };
        let fulls = [FULL_DENSITY; 3];
        let value = mosaic.sample(40.3, 77.8, fulls);
        let expected = f64::from(crate::pollen_field::dequantize(100, FULL_DENSITY));
        assert!((value[0] - expected).abs() < 1e-6);
        assert_eq!(value[1], 0.0);
    }

    #[test]
    fn a_row_file_carries_its_header() {
        let bytes = encode_row(4, &[0, 7, 255]);
        assert_eq!(&bytes[..4], b"PLNE");
        assert_eq!(bytes[6], 4);
        assert_eq!(bytes[7], 1);
        assert_eq!(
            u32::from_le_bytes(bytes[8..12].try_into().expect("four")),
            3
        );
        assert_eq!(&bytes[12..], &[0, 7, 255]);
    }
}
