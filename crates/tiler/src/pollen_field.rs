//! The pollen-field pass: each slot's tree pollen emission per m² of ground after the round
//! near-tree core, plus the canopy no inventory names, as data tiles the client colors by tree.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rayon::prelude::*;

use crate::Fallible;
use crate::binfmt::{self, LAND_FORMAT};
use crate::deposit::{TreeIndex, deposit_disc, deposit_point};
use crate::geometry::{self, PolygonGrid, PolygonSet, Projection};
use crate::manifest::{Bounds, City};
use crate::raster::{
    EQUATOR_METERS_PER_PIXEL, LandMask, MIN_ZOOM, TILE_SIZE, Tile, encode_webp_lossless,
    lat_to_pixel_y, lng_to_pixel_x, pixel_x_to_lng, pixel_y_to_lat, plan_bounds, rasterize_land,
};

/// The finest level, rendered from the sources; every coarser one is averaged from its children.
pub(crate) const POLLEN_MAX_ZOOM: u32 = 14;
/// Slots 0..9 named genera, 10 "other wind-pollinated", 11 unnamed canopy.
pub(crate) const SLOTS: usize = 12;
/// Three slots per tile in RGB with opaque alpha, as the genus field.
pub(crate) const SLOTS_PER_TILE: usize = 3;
/// Packed tiles per position.
pub(crate) const LAYERS: usize = SLOTS.div_ceil(SLOTS_PER_TILE);
/// One tile plane's pixels.
const PLANE: usize = TILE_SIZE * TILE_SIZE;
/// The emitting slots' last; slot 11 is the unnamed canopy.
const OTHER_SLOT: usize = 10;
const UNNAMED_SLOT: usize = 11;

/// A tile byte's full scale for slots 0..10, in emission units per m²; src/pollen/scale.ts's
/// FULL_DENSITY must match.
pub(crate) const FULL_DENSITY: f32 = 1.0;
/// Slot 11's full scale, a cover fraction.
pub(crate) const FULL_COVER: f32 = 1.0;

/// The round core's e-folding distance, from the measured drop to 22% by 25 m from one birch.
const CORE_METERS: f64 = 17.0;
/// The core's cut, three e-foldings out.
const CORE_RADIUS_METERS: f64 = 51.0;

/// An opaque pixel holding nothing.
const OPAQUE_ZERO: [u8; 4] = [0, 0, 0, 255];

// Below a pixel's width a crown is a point, deposited bilinearly so its emission survives.
const POINT_CROWN_PX: f64 = 1.0;
// The canopy polygons are drawn at 4x and averaged, as the canopy pass does.
const SUPERSAMPLE: usize = 4;

const MAGIC: &[u8; 4] = b"PLNS";
const FORMAT: u16 = 1;
const HEADER_BYTES: usize = 12;
const RECORD_BYTES: usize = 12;
// The source file's emission field is tenths.
const EMISSION_UNIT: f64 = 0.1;
// The source file's slot for a named genus that makes no pollen we count.
const NO_POLLEN: u8 = 254;

pub struct Args {
    pub data: PathBuf,
    pub tiles: PathBuf,
}

/// One tree of `data/pollen/<id>.bin`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Source {
    pub(crate) lng: f64,
    pub(crate) lat: f64,
    pub(crate) crown_m: f64,
    pub(crate) slot: u8,
    pub(crate) emission: f64, // relative units, after the file's tenths
}

/// Reads a PLNS v1 file, failing on a wrong magic, version or length.
pub(crate) fn read_sources(path: &Path) -> Fallible<Vec<Source>> {
    let bytes = fs::read(path)?;
    parse_sources(&bytes).map_err(|error| format!("{}: {error}", path.display()).into())
}

fn parse_sources(bytes: &[u8]) -> Fallible<Vec<Source>> {
    if bytes.len() < HEADER_BYTES || &bytes[0..4] != MAGIC {
        return Err("not a PLNS file".into());
    }
    let version = u16::from_le_bytes([bytes[4], bytes[5]]);
    if version != FORMAT {
        return Err(format!("PLNS v{version}, expected v{FORMAT}").into());
    }
    let count = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    if bytes.len() != HEADER_BYTES + count * RECORD_BYTES {
        return Err(format!(
            "{count} records need {} bytes",
            HEADER_BYTES + count * RECORD_BYTES
        )
        .into());
    }
    Ok(bytes[HEADER_BYTES..]
        .as_chunks::<RECORD_BYTES>()
        .0
        .iter()
        .map(|record| {
            let lng = i32::from_le_bytes([record[0], record[1], record[2], record[3]]);
            let lat = i32::from_le_bytes([record[4], record[5], record[6], record[7]]);
            Source {
                lng: f64::from(lng) / 1e7,
                lat: f64::from(lat) / 1e7,
                crown_m: f64::from(record[8]) / 10.0,
                slot: record[9],
                emission: f64::from(u16::from_le_bytes([record[10], record[11]])) * EMISSION_UNIT,
            }
        })
        .collect())
}

/// A tree's payload in the index: its slot and emission.
#[derive(Clone, Copy, Default)]
struct Payload {
    slot: u8,
    emission: f64,
}

/// One city's sources in meter space, its land, and its canopy when it has one.
struct Field {
    trees: TreeIndex<Payload>,
    land: LandMask,
    canopy: Option<(PolygonSet, PolygonGrid)>,
    projection: Projection,
    tree_count: usize,
}

fn read_field(city: &City, data: &Path) -> Fallible<Option<Field>> {
    let path = data.join("pollen").join(format!("{}.bin", city.id));
    if !path.is_file() {
        return Ok(None);
    }
    let sources = read_sources(&path)?;
    let projection = Projection::new(&city.bounds);
    let xs: Vec<f64> = sources.iter().map(|tree| projection.x(tree.lng)).collect();
    let ys: Vec<f64> = sources.iter().map(|tree| projection.y(tree.lat)).collect();
    let crowns: Vec<f64> = sources.iter().map(|tree| tree.crown_m).collect();
    let payloads: Vec<Payload> = sources
        .iter()
        .map(|tree| Payload {
            slot: tree.slot,
            emission: tree.emission,
        })
        .collect();
    let land = binfmt::read_polygons(
        &data.join("land").join(&city.field.land.file),
        "LAND",
        LAND_FORMAT,
    )?;
    let canopy = match &city.field.canopy {
        Some(layer) => {
            let set = geometry::flatten_canopy(&mut binfmt::read_canopy_batches(
                &data.join("canopy").join(&layer.file),
            )?);
            let grid = PolygonGrid::new(&set);
            Some((set, grid))
        }
        None => None,
    };
    Ok(Some(Field {
        trees: TreeIndex::new(&xs, &ys, &crowns, &payloads),
        land: rasterize_land(&land, &city.bounds, &projection),
        canopy,
        projection,
        tree_count: sources.len(),
    }))
}

/// Meters per pixel at a tile's center.
fn meters_per_pixel(tile: &Tile) -> f64 {
    let center_y = (f64::from(tile.y) + 0.5) * TILE_SIZE as f64;
    let center_lat = pixel_y_to_lat(center_y, tile.zoom);
    EQUATOR_METERS_PER_PIXEL * center_lat.to_radians().cos() / f64::from(1u32 << tile.zoom)
}

/// The round core as a square of weights `2 · radius + 1` wide, normalized to sum to 1.
pub(crate) fn core_kernel(meters_per_pixel: f64) -> (Vec<f32>, usize) {
    let radius = (CORE_RADIUS_METERS / meters_per_pixel).ceil() as usize;
    let width = 2 * radius + 1;
    let mut weights = vec![0f64; width * width];
    for dy in 0..width {
        for dx in 0..width {
            let meters =
                (dx as f64 - radius as f64).hypot(dy as f64 - radius as f64) * meters_per_pixel;
            if meters <= CORE_RADIUS_METERS {
                weights[dy * width + dx] = (-meters / CORE_METERS).exp();
            }
        }
    }
    let total: f64 = weights.iter().sum();
    (
        weights
            .iter()
            .map(|weight| (weight / total) as f32)
            .collect(),
        radius,
    )
}

/// `plane` (`padded` wide, a `halo` ring around the tile) convolved with the core, tile-sized.
pub(crate) fn convolve(
    plane: &[f32],
    padded: usize,
    halo: usize,
    kernel: &[f32],
    radius: usize,
) -> Vec<f32> {
    let width = 2 * radius + 1;
    let mut out = vec![0f32; TILE_SIZE * TILE_SIZE];
    for out_row in 0..TILE_SIZE {
        for out_col in 0..TILE_SIZE {
            let mut sum = 0f32;
            for ky in 0..width {
                let row = (out_row + halo + ky - radius) * padded + out_col + halo - radius;
                let taps = &kernel[ky * width..(ky + 1) * width];
                for (kx, weight) in taps.iter().enumerate() {
                    sum += plane[row + kx] * weight;
                }
            }
            out[out_row * TILE_SIZE + out_col] = sum;
        }
    }
    out
}

/// A value over its full scale as a byte, square-rooted so a faint plume keeps its precision.
pub(crate) fn quantize(value: f32, full: f32) -> u8 {
    ((value / full).clamp(0.0, 1.0).sqrt() * 255.0).round() as u8
}

/// A byte back to the value it stands for.
pub(crate) fn dequantize(byte: u8, full: f32) -> f32 {
    let root = f32::from(byte) / 255.0;
    root * root * full
}

fn full_scale(slot: usize) -> f32 {
    if slot == UNNAMED_SLOT {
        FULL_COVER
    } else {
        FULL_DENSITY
    }
}

/// One z14 tile's twelve planes, or None when nothing reaches it.
fn render_sources(field: &Field, tile: &Tile) -> Option<Vec<f32>> {
    let zoom = tile.zoom;
    let mpp = meters_per_pixel(tile);
    let (kernel, radius) = core_kernel(mpp);
    let halo = radius;
    let padded = TILE_SIZE + 2 * halo;
    let pad_origin_x = f64::from(tile.x) * TILE_SIZE as f64 - halo as f64;
    let pad_origin_y = f64::from(tile.y) * TILE_SIZE as f64 - halo as f64;
    let pixel_area = mpp * mpp;

    let min_x = field.projection.x(pixel_x_to_lng(pad_origin_x, zoom));
    let max_x = field
        .projection
        .x(pixel_x_to_lng(pad_origin_x + padded as f64, zoom));
    let min_y = field
        .projection
        .y(pixel_y_to_lat(pad_origin_y + padded as f64, zoom));
    let max_y = field.projection.y(pixel_y_to_lat(pad_origin_y, zoom));

    let plane_len = padded * padded;
    let mut planes = vec![0f32; plane_len * SLOTS];
    let mut named = vec![0f32; plane_len];
    let mut touched = [false; SLOTS];
    field.trees.for_each_in_box(
        min_x,
        min_y,
        max_x,
        max_y,
        field.trees.max_crown_m(),
        |mx, my, crown_m, payload| {
            let pixel_x = lng_to_pixel_x(field.projection.lng(mx), zoom) - pad_origin_x;
            let pixel_y = lat_to_pixel_y(field.projection.lat(my), zoom) - pad_origin_y;
            let radius_px = crown_m / mpp;
            let point = radius_px < POINT_CROWN_PX;
            if point {
                deposit_point(
                    &mut named,
                    padded,
                    pixel_x,
                    pixel_y,
                    std::f64::consts::PI * radius_px * radius_px,
                );
            } else {
                deposit_disc(&mut named, padded, pixel_x, pixel_y, radius_px, 1.0);
            }
            let slot = usize::from(payload.slot);
            if payload.slot != NO_POLLEN && slot <= OTHER_SLOT && payload.emission > 0.0 {
                let plane = &mut planes[slot * plane_len..(slot + 1) * plane_len];
                let crown_area = std::f64::consts::PI * crown_m * crown_m;
                if point || crown_area <= 0.0 {
                    deposit_point(
                        plane,
                        padded,
                        pixel_x,
                        pixel_y,
                        payload.emission / pixel_area,
                    );
                } else {
                    deposit_disc(
                        plane,
                        padded,
                        pixel_x,
                        pixel_y,
                        radius_px,
                        payload.emission / crown_area,
                    );
                }
                touched[slot] = true;
            }
        },
    );

    let canopy = field
        .canopy
        .as_ref()
        .and_then(|(set, grid)| canopy_cover(set, grid, zoom, pad_origin_x, pad_origin_y, padded));
    if let Some(cover) = &canopy {
        let unnamed = &mut planes[UNNAMED_SLOT * plane_len..(UNNAMED_SLOT + 1) * plane_len];
        touched[UNNAMED_SLOT] = unnamed_cover(cover, &named, unnamed);
    }
    if !touched.iter().any(|slot| *slot) {
        return None;
    }

    // Water at each pixel center, so the core's spread over a shoreline is cut back to the land.
    let land_cols: Vec<Option<usize>> = (0..TILE_SIZE)
        .map(|col| {
            let lng = pixel_x_to_lng(pad_origin_x + (halo + col) as f64 + 0.5, zoom);
            field.land.column(field.projection.x(lng))
        })
        .collect();
    let land_rows: Vec<Option<usize>> = (0..TILE_SIZE)
        .map(|row| {
            let lat = pixel_y_to_lat(pad_origin_y + (halo + row) as f64 + 0.5, zoom);
            field.land.row_base(field.projection.y(lat))
        })
        .collect();

    let mut out = vec![0f32; TILE_SIZE * TILE_SIZE * SLOTS];
    for slot in (0..SLOTS).filter(|slot| touched[*slot]) {
        let plane = &planes[slot * plane_len..(slot + 1) * plane_len];
        let cored = convolve(plane, padded, halo, &kernel, radius);
        let target = &mut out[slot * TILE_SIZE * TILE_SIZE..(slot + 1) * TILE_SIZE * TILE_SIZE];
        for (row, base) in land_rows.iter().enumerate() {
            let Some(base) = base else { continue };
            for (col, column) in land_cols.iter().enumerate() {
                let Some(column) = column else { continue };
                if field.land.is_land(*base, *column) {
                    target[row * TILE_SIZE + col] = cored[row * TILE_SIZE + col];
                }
            }
        }
    }
    Some(out)
}

/// Canopy cover no known-genus crown explains, into `out`; whether any pixel holds some.
fn unnamed_cover(cover: &[f32], named: &[f32], out: &mut [f32]) -> bool {
    let mut any = false;
    for ((out, cover), named) in out.iter_mut().zip(cover).zip(named) {
        *out = (cover - named.min(1.0)).max(0.0);
        any |= *out > 0.0;
    }
    any
}

/// The canopy polygons' cover fraction over a padded tile, or None where none reaches it.
fn canopy_cover(
    set: &PolygonSet,
    grid: &PolygonGrid,
    zoom: u32,
    pad_origin_x: f64,
    pad_origin_y: f64,
    padded: usize,
) -> Option<Vec<f32>> {
    let clip = Bounds {
        west: pixel_x_to_lng(pad_origin_x, zoom),
        east: pixel_x_to_lng(pad_origin_x + padded as f64, zoom),
        north: pixel_y_to_lat(pad_origin_y, zoom),
        south: pixel_y_to_lat(pad_origin_y + padded as f64, zoom),
    };
    let mut candidates: Vec<u32> = Vec::new();
    grid.candidates(&clip, &mut candidates);
    if candidates.is_empty() {
        return None;
    }
    let scale = SUPERSAMPLE as f64;
    let width = padded * SUPERSAMPLE;
    let mut mask = vec![0u8; width * width];
    let drawn = geometry::fill_polygons_indexed(
        &mut mask,
        width,
        width,
        set,
        &candidates,
        &clip,
        |lng, lat| {
            (
                (lng_to_pixel_x(lng, zoom) - pad_origin_x) * scale,
                (lat_to_pixel_y(lat, zoom) - pad_origin_y) * scale,
            )
        },
    );
    if drawn == 0 {
        return None;
    }
    let subpixels = (SUPERSAMPLE * SUPERSAMPLE) as f32;
    let mut cover = vec![0f32; padded * padded];
    for pixel_y in 0..padded {
        for pixel_x in 0..padded {
            let mut covered = 0u32;
            for sub_y in 0..SUPERSAMPLE {
                let row = (pixel_y * SUPERSAMPLE + sub_y) * width + pixel_x * SUPERSAMPLE;
                for sub_x in 0..SUPERSAMPLE {
                    covered += u32::from(mask[row + sub_x]);
                }
            }
            cover[pixel_y * padded + pixel_x] = covered as f32 / subpixels;
        }
    }
    Some(cover)
}

/// One position's twelve quantized planes packed into `LAYERS` RGBA tiles; None for an empty one.
fn pack(bytes: &[u8]) -> Vec<Option<Vec<u8>>> {
    (0..LAYERS)
        .map(|layer| {
            let mut pixels = OPAQUE_ZERO.repeat(TILE_SIZE * TILE_SIZE);
            let mut painted = false;
            for channel in 0..SLOTS_PER_TILE {
                let slot = layer * SLOTS_PER_TILE + channel;
                let plane =
                    &bytes[slot * TILE_SIZE * TILE_SIZE..(slot + 1) * TILE_SIZE * TILE_SIZE];
                for (pixel, byte) in plane.iter().enumerate() {
                    pixels[pixel * 4 + channel] = *byte;
                    painted |= *byte > 0;
                }
            }
            painted.then_some(pixels)
        })
        .collect()
}

/// A tile's per-zoom and z14 byte counts.
#[derive(Clone)]
struct Stats {
    tiles: usize,
    painted: usize,
    bytes: usize,
    // z14 only: per slot, how many pixels hold each byte value.
    histogram: Vec<[u64; 256]>,
}

impl Default for Stats {
    fn default() -> Self {
        Stats {
            tiles: 0,
            painted: 0,
            bytes: 0,
            histogram: vec![[0u64; 256]; SLOTS],
        }
    }
}

impl Stats {
    fn add(mut self, other: Stats) -> Stats {
        self.tiles += other.tiles;
        self.painted += other.painted;
        self.bytes += other.bytes;
        for (mine, theirs) in self.histogram.iter_mut().zip(&other.histogram) {
            for (count, more) in mine.iter_mut().zip(theirs) {
                *count += more;
            }
        }
        self
    }
}

fn tile_path(directory: &Path, zoom: u32, x: u32, y: u32) -> PathBuf {
    directory
        .join(zoom.to_string())
        .join(x.to_string())
        .join(format!("{y}.webp"))
}

/// Writes one position's layers; an empty layer gets the shared blank.
fn write_layers(
    directories: &[PathBuf],
    blank: &[u8],
    tile: &Tile,
    bytes: Option<&[u8]>,
) -> Fallible<Stats> {
    let packed = match bytes {
        Some(bytes) => pack(bytes),
        None => vec![None; LAYERS],
    };
    let mut stats = Stats::default();
    for (directory, layer) in directories.iter().zip(packed) {
        let painted = layer.is_some();
        let encoded = layer.map(|pixels| encode_webp_lossless(&pixels));
        let webp = encoded.as_deref().unwrap_or(blank);
        fs::write(tile_path(directory, tile.zoom, tile.x, tile.y), webp)?;
        stats.tiles += 1;
        stats.painted += usize::from(painted);
        stats.bytes += webp.len();
    }
    Ok(stats)
}

/// A z14 position from the sources.
fn render_leaf(
    field: &Field,
    directories: &[PathBuf],
    blank: &[u8],
    tile: &Tile,
) -> Fallible<Stats> {
    let planes = render_sources(field, tile);
    let bytes: Option<Vec<u8>> = planes.map(|planes| {
        planes
            .as_chunks::<PLANE>()
            .0
            .iter()
            .enumerate()
            .flat_map(|(slot, plane)| {
                plane
                    .iter()
                    .map(move |value| quantize(*value, full_scale(slot)))
            })
            .collect()
    });
    let mut stats = write_layers(directories, blank, tile, bytes.as_deref())?;
    if let Some(bytes) = &bytes {
        for (slot, plane) in bytes.as_chunks::<PLANE>().0.iter().enumerate() {
            for byte in plane {
                stats.histogram[slot][usize::from(*byte)] += 1;
            }
        }
    }
    Ok(stats)
}

/// Decodes one stored tile into its three slots' bytes, or None for a missing or blank one.
pub(crate) fn decode_layer(
    path: &Path,
    blank: &[u8],
) -> Fallible<Option<Vec<[u8; SLOTS_PER_TILE]>>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if bytes == blank {
        return Ok(None);
    }
    let image = webp::Decoder::new(&bytes)
        .decode()
        .ok_or_else(|| format!("{}: not a decodable webp", path.display()))?;
    let stride = if image.is_alpha() { 4 } else { 3 };
    if image.width() as usize != TILE_SIZE || image.height() as usize != TILE_SIZE {
        return Err(format!("{}: not a {TILE_SIZE}px tile", path.display()).into());
    }
    Ok(Some(
        image
            .chunks_exact(stride)
            .map(|pixel| [pixel[0], pixel[1], pixel[2]])
            .collect(),
    ))
}

/// A coarser position, each pixel the mean of the 2×2 child pixels under it in linear value.
fn render_parent(directories: &[PathBuf], blank: &[u8], tile: &Tile) -> Fallible<Stats> {
    let mut sums = vec![0f32; TILE_SIZE * TILE_SIZE * SLOTS];
    let mut any = false;
    for (layer, directory) in directories.iter().enumerate() {
        for (dx, dy) in [(0u32, 0u32), (1, 0), (0, 1), (1, 1)] {
            let child = tile_path(directory, tile.zoom + 1, 2 * tile.x + dx, 2 * tile.y + dy);
            let Some(pixels) = decode_layer(&child, blank)? else {
                continue;
            };
            any = true;
            let half = TILE_SIZE / 2;
            for (index, pixel) in pixels.iter().enumerate() {
                let (cx, cy) = (index % TILE_SIZE, index / TILE_SIZE);
                let at = (cy / 2 + dy as usize * half) * TILE_SIZE + cx / 2 + dx as usize * half;
                for (channel, byte) in pixel.iter().enumerate() {
                    let slot = layer * SLOTS_PER_TILE + channel;
                    sums[slot * TILE_SIZE * TILE_SIZE + at] +=
                        dequantize(*byte, full_scale(slot)) / 4.0;
                }
            }
        }
    }
    let bytes: Option<Vec<u8>> = any.then(|| {
        sums.as_chunks::<PLANE>()
            .0
            .iter()
            .enumerate()
            .flat_map(|(slot, plane)| {
                plane
                    .iter()
                    .map(move |value| quantize(*value, full_scale(slot)))
            })
            .collect()
    });
    write_layers(directories, blank, tile, bytes.as_deref())
}

/// The p50, p90, p99 and p99.9 nonzero byte of a histogram, and the nonzero count.
fn percentiles(histogram: &[u64; 256]) -> ([u8; 4], u64) {
    let nonzero: u64 = histogram[1..].iter().sum();
    let mut found = [0u8; 4];
    if nonzero == 0 {
        return (found, 0);
    }
    for (slot, fraction) in [0.5, 0.9, 0.99, 0.999].iter().enumerate() {
        let target = (fraction * nonzero as f64).ceil() as u64;
        let mut seen = 0;
        for (byte, count) in histogram.iter().enumerate().skip(1) {
            seen += count;
            if seen >= target {
                found[slot] = byte as u8;
                break;
            }
        }
    }
    (found, nonzero)
}

/// Renders one city's pyramid: z14 from its sources, each coarser level from the one below.
pub fn run(args: &Args, city: &City) -> Fallible<()> {
    let started = Instant::now();
    let Some(field) = read_field(city, &args.data)? else {
        eprintln!("{}: no pollen sources; nothing to render", city.id);
        return Ok(());
    };
    eprintln!(
        "{}: {} pollen sources read in {:.1}s",
        city.id,
        field.tree_count,
        started.elapsed().as_secs_f64()
    );

    let directories: Vec<PathBuf> = (0..LAYERS)
        .map(|layer| args.tiles.join(layer.to_string()))
        .collect();
    let plan = plan_bounds(&[city.bounds], POLLEN_MAX_ZOOM);
    for directory in &directories {
        for tile in &plan {
            fs::create_dir_all(
                directory
                    .join(tile.zoom.to_string())
                    .join(tile.x.to_string()),
            )?;
        }
    }
    let blank = encode_webp_lossless(&OPAQUE_ZERO.repeat(TILE_SIZE * TILE_SIZE));

    let mut total = Stats::default();
    for zoom in (MIN_ZOOM..=POLLEN_MAX_ZOOM).rev() {
        let level_started = Instant::now();
        let tiles: Vec<&Tile> = plan.iter().filter(|tile| tile.zoom == zoom).collect();
        let stats = tiles
            .par_iter()
            .map(|tile| {
                if zoom == POLLEN_MAX_ZOOM {
                    render_leaf(&field, &directories, &blank, tile)
                } else {
                    render_parent(&directories, &blank, tile)
                }
            })
            .try_reduce(Stats::default, |left, right| Ok(left.add(right)))?;
        eprintln!(
            "{}: z{zoom}: {} pollen-field tiles, {} painted, {:.1} MiB in {:.1}s",
            city.id,
            stats.tiles,
            stats.painted,
            stats.bytes as f64 / 1024.0 / 1024.0,
            level_started.elapsed().as_secs_f64()
        );
        if zoom == POLLEN_MAX_ZOOM {
            let mut nonzero_emitting = 0;
            let mut clipped_emitting = 0;
            for (slot, histogram) in stats.histogram.iter().enumerate() {
                let (found, nonzero) = percentiles(histogram);
                let clipped = histogram[255];
                if slot <= OTHER_SLOT {
                    nonzero_emitting += nonzero;
                    clipped_emitting += clipped;
                }
                eprintln!(
                    "{}:   slot {slot}: {nonzero} nonzero px, p50 {} p90 {} p99 {} p99.9 {}, {:.3}% at 255",
                    city.id,
                    found[0],
                    found[1],
                    found[2],
                    found[3],
                    if nonzero > 0 {
                        100.0 * clipped as f64 / nonzero as f64
                    } else {
                        0.0
                    }
                );
            }
            eprintln!(
                "{}:   slots 0-10: {:.3}% of nonzero pixels at 255",
                city.id,
                if nonzero_emitting > 0 {
                    100.0 * clipped_emitting as f64 / nonzero_emitting as f64
                } else {
                    0.0
                }
            );
        }
        total = total.add(stats);
    }
    eprintln!(
        "{}: wrote {} pollen-field tiles (z{MIN_ZOOM}-z{POLLEN_MAX_ZOOM}, {} painted, {:.1} MiB) in {:.1}s",
        city.id,
        total.tiles,
        total.painted,
        total.bytes as f64 / 1024.0 / 1024.0,
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(lng: f64, lat: f64, crown_dm: u8, slot: u8, emission: u16) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(((lng * 1e7).round() as i32).to_le_bytes());
        bytes.extend(((lat * 1e7).round() as i32).to_le_bytes());
        bytes.push(crown_dm);
        bytes.push(slot);
        bytes.extend(emission.to_le_bytes());
        bytes
    }

    fn file(records: &[Vec<u8>]) -> Vec<u8> {
        let mut bytes = b"PLNS".to_vec();
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(0u16.to_le_bytes());
        bytes.extend((records.len() as u32).to_le_bytes());
        for record in records {
            bytes.extend(record);
        }
        bytes
    }

    #[test]
    fn the_reader_round_trips_a_file() {
        let bytes = file(&[
            record(-73.98, 40.73, 42, 3, 920),
            record(-90.2, 38.6, 0, 254, 0),
        ]);
        let sources = parse_sources(&bytes).expect("a file");
        assert_eq!(sources.len(), 2);
        assert!((sources[0].lng + 73.98).abs() < 1e-6);
        assert!((sources[0].lat - 40.73).abs() < 1e-6);
        assert!((sources[0].crown_m - 4.2).abs() < 1e-9);
        assert_eq!(sources[0].slot, 3);
        assert!((sources[0].emission - 92.0).abs() < 1e-9);
        assert_eq!(sources[1].slot, 254);
    }

    #[test]
    fn the_reader_rejects_a_short_or_foreign_file() {
        let mut bytes = file(&[record(0.0, 0.0, 1, 0, 1)]);
        bytes.pop();
        assert!(parse_sources(&bytes).is_err());
        assert!(parse_sources(b"TREE\x01\x00\x00\x00\x00\x00\x00\x00").is_err());
    }

    /// A city of one tree at the center of z14 tile (4825, 6156).
    fn one_tree(crown_m: f64, slot: u8, emission: f64, canopy: bool) -> (Field, Tile) {
        let tile = Tile {
            zoom: 14,
            x: 4825,
            y: 6156,
            members: vec![0],
        };
        let center_x = (f64::from(tile.x) + 0.5) * TILE_SIZE as f64;
        let center_y = (f64::from(tile.y) + 0.5) * TILE_SIZE as f64;
        let (lng, lat) = (pixel_x_to_lng(center_x, 14), pixel_y_to_lat(center_y, 14));
        let bounds = Bounds {
            south: lat - 0.05,
            west: lng - 0.05,
            north: lat + 0.05,
            east: lng + 0.05,
        };
        let projection = Projection::new(&bounds);
        let square = |half: f64| -> crate::binfmt::Polygon {
            let corner = |dlng: f64, dlat: f64| crate::binfmt::Coord {
                lng: lng + dlng,
                lat: lat + dlat,
            };
            vec![vec![
                corner(-half, -half),
                corner(half, -half),
                corner(half, half),
                corner(-half, half),
            ]]
        };
        let land = rasterize_land(&[square(0.04)], &bounds, &projection);
        let canopy = canopy.then(|| {
            let set = geometry::flatten(&[square(0.002)]);
            let grid = PolygonGrid::new(&set);
            (set, grid)
        });
        let field = Field {
            trees: TreeIndex::new(
                &[projection.x(lng)],
                &[projection.y(lat)],
                &[crown_m],
                &[Payload { slot, emission }],
            ),
            land,
            canopy,
            projection,
            tree_count: 1,
        };
        (field, tile)
    }

    fn plane(planes: &[f32], slot: usize) -> &[f32] {
        &planes[slot * TILE_SIZE * TILE_SIZE..(slot + 1) * TILE_SIZE * TILE_SIZE]
    }

    #[test]
    fn one_tree_deposits_its_whole_emission_through_the_core() {
        for crown_m in [0.3, 6.0] {
            let (field, tile) = one_tree(crown_m, 2, 50.0, false);
            let planes = render_sources(&field, &tile).expect("a painted tile");
            let area = meters_per_pixel(&tile).powi(2);
            let total: f64 = plane(&planes, 2)
                .iter()
                .map(|value| f64::from(*value) * area)
                .sum();
            assert!(
                (total - 50.0).abs() / 50.0 < 0.01,
                "crown {crown_m}: {total}"
            );
            assert!(plane(&planes, 0).iter().all(|value| *value == 0.0));
        }
    }

    #[test]
    fn the_core_keeps_the_sum() {
        let (kernel, radius) = core_kernel(7.3);
        let total: f32 = kernel.iter().sum();
        assert!((total - 1.0).abs() < 1e-5);
        let padded = TILE_SIZE + 2 * radius;
        let mut plane = vec![0f32; padded * padded];
        plane[(radius + 100) * padded + radius + 100] = 3.0;
        let out = convolve(&plane, padded, radius, &kernel, radius);
        assert!((out.iter().sum::<f32>() - 3.0).abs() < 1e-4);
    }

    #[test]
    fn unnamed_canopy_is_zero_under_a_named_crown_and_positive_under_bare_canopy() {
        let (field, tile) = one_tree(20.0, NO_POLLEN, 0.0, true);
        let padded = TILE_SIZE;
        let origin_x = f64::from(tile.x) * TILE_SIZE as f64;
        let origin_y = f64::from(tile.y) * TILE_SIZE as f64;
        let (set, grid) = field.canopy.as_ref().expect("a canopy");
        let cover = canopy_cover(set, grid, 14, origin_x, origin_y, padded).expect("a cover");
        let mut named = vec![0f32; padded * padded];
        let radius = 20.0 / meters_per_pixel(&tile);
        let middle = TILE_SIZE as f64 / 2.0;
        deposit_disc(&mut named, padded, middle, middle, radius, 1.0);
        let mut unnamed = vec![0f32; padded * padded];
        assert!(unnamed_cover(&cover, &named, &mut unnamed));
        let center = (TILE_SIZE / 2) * TILE_SIZE + TILE_SIZE / 2;
        assert_eq!(unnamed[center], 0.0);
        assert!((unnamed[center + 10] - 1.0).abs() < 1e-6);

        // Cored, the bare canopy still reads.
        let planes = render_sources(&field, &tile).expect("a painted tile");
        assert!(plane(&planes, UNNAMED_SLOT)[center + 10] > 0.9);
    }

    #[test]
    fn a_parent_is_the_mean_of_its_children() {
        let root = std::env::temp_dir().join(format!("pollen-parent-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let directories: Vec<PathBuf> = (0..LAYERS)
            .map(|layer| root.join(layer.to_string()))
            .collect();
        let blank = encode_webp_lossless(&OPAQUE_ZERO.repeat(TILE_SIZE * TILE_SIZE));
        let parent = Tile {
            zoom: 13,
            x: 10,
            y: 20,
            members: vec![0],
        };
        let value = 0.36f32;
        let byte = quantize(value, FULL_DENSITY);
        for directory in &directories {
            for column in [20, 21] {
                fs::create_dir_all(directory.join("14").join(column.to_string()))
                    .expect("a directory");
            }
            fs::create_dir_all(directory.join("13").join("10")).expect("a directory");
        }
        // Slot 0 at `value` all over one child; the other three missing.
        let mut bytes = vec![0u8; TILE_SIZE * TILE_SIZE * SLOTS];
        bytes[..TILE_SIZE * TILE_SIZE].fill(byte);
        let child = Tile {
            zoom: 14,
            x: 20,
            y: 40,
            members: vec![0],
        };
        write_layers(&directories, &blank, &child, Some(&bytes)).expect("a child");
        render_parent(&directories, &blank, &parent).expect("a parent");
        let parent_pixels = decode_layer(&tile_path(&directories[0], 13, 10, 20), &blank)
            .expect("a decode")
            .expect("a painted parent");
        assert_eq!(parent_pixels[0][0], byte);
        assert_eq!(parent_pixels[TILE_SIZE - 1][0], 0);
        assert_eq!(parent_pixels[0][1], 0);
        fs::remove_dir_all(&root).expect("a cleanup");
    }
}
