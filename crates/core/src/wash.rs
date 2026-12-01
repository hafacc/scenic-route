//! Washes: overlay tiles that carry values rather than colors, colored through a palette ramp.
//!
//! A port of the web's tile worker (`web/src/tiles/magnify.ts` resamples the baked value tiles,
//! `web/src/tiles/theme-gl.ts` colors them), drawn on the CPU so the native apps hand MapLibre the
//! same picture the web draws. Canopy is the first; the other washes share the cut and the ramp.

use std::io::Cursor;

use crate::DecodeError;

/// The side of a baked value tile and of a map tile at ratio 1, in pixels.
pub const TILE_SIZE: usize = 256;

// Source pixels kept around a magnified tile so the cubic filter never reads the cut's clamped edge.
const MARGIN_PX: usize = 4;

/// The finest level the canopy pyramid is baked at; deeper tiles are magnified from it.
pub const CANOPY_MAX_NATIVE_ZOOM: u32 = 15;

/// The coarsest level the canopy pyramid is baked at.
pub const CANOPY_MIN_ZOOM: u32 = 9;

/// The map's light or dark palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    /// The day palette.
    Light,
    /// The night palette.
    Dark,
}

/// One channel of a value tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    /// The first byte of a pixel.
    Red,
    /// The second byte.
    Green,
    /// The third byte.
    Blue,
    /// The fourth byte.
    Alpha,
}

impl Channel {
    fn offset(self) -> usize {
        match self {
            Self::Red => 0,
            Self::Green => 1,
            Self::Blue => 2,
            Self::Alpha => 3,
        }
    }
}

/// How a value tile is colored: the web's `Ramp` (`web/src/theme/palette.ts`).
#[derive(Clone, Debug, PartialEq)]
pub struct Ramp {
    /// Colors low to high; one stop is a flat color the value only sets the opacity of.
    pub stops: Vec<[u8; 3]>,
    /// The channel that picks the color.
    pub value: Channel,
    /// The channel value, on 0..1, that reaches the top stop.
    pub value_full: f32,
    /// The channel that sets the opacity.
    pub alpha: Channel,
    /// The channel value, on 0..1, that reaches full opacity.
    pub alpha_full: f32,
    /// Exponent on the normalized opacity value.
    pub alpha_curve: f32,
    /// The opacity a saturated value reaches, on 0..1.
    pub max_alpha: f32,
    /// A channel that multiplies the color, for a layer carrying its own shading.
    pub relief: Option<Channel>,
    /// What the relief channel is multiplied back out by.
    pub relief_scale: f32,
}

fn hex(color: u32) -> [u8; 3] {
    let [_, red, green, blue] = color.to_be_bytes();
    [red, green, blue]
}

// Mean cover is single digits and leafy streets 30-60%, so full green is pinned here.
const COVER_FULL: f32 = 0.55;

/// The canopy's ramp: tree-covered fraction in alpha, colored and faded by it.
pub fn canopy_ramp(theme: Theme) -> Ramp {
    let (stops, max_alpha) = match theme {
        Theme::Light => (
            [
                0xccfbf1, 0x99f6e4, 0x5eead4, 0x2dd4bf, 0x14b8a6, 0x0d9488, 0x0f766e,
            ],
            0.62,
        ),
        Theme::Dark => (
            [
                0x1c4b47, 0x23625c, 0x2d7a71, 0x3a9488, 0x4dada0, 0x6cc6b8, 0x94ded1,
            ],
            0.58,
        ),
    };
    Ramp {
        stops: stops.into_iter().map(hex).collect(),
        value: Channel::Alpha,
        value_full: COVER_FULL,
        alpha: Channel::Alpha,
        alpha_full: COVER_FULL,
        alpha_curve: 0.5,
        max_alpha,
        relief: None,
        relief_scale: 1.0,
    }
}

impl Ramp {
    // The stops on 0..1.
    pub(crate) fn unit_stops(&self) -> Vec<[f32; 3]> {
        self.stops
            .iter()
            .map(|stop| stop.map(|byte| f32::from(byte) / 255.0))
            .collect()
    }
}

// The color `share` of the way, on 0..1, along `stops`.
pub(crate) fn color_along(stops: &[[f32; 3]], share: f32) -> [f32; 3] {
    if stops.len() > 1 {
        let position = share.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
        let low = (position.floor() as usize).min(stops.len() - 2);
        let blend = position - low as f32;
        std::array::from_fn(|index| {
            stops[low][index] + (stops[low + 1][index] - stops[low][index]) * blend
        })
    } else {
        stops[0]
    }
}

/// A tile of the slippy-map grid, in 256 px tile zoom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TileId {
    /// The zoom level.
    pub z: u32,
    /// The column, from the west.
    pub x: u32,
    /// The row, from the north.
    pub y: u32,
}

/// Where a map tile lies in the baked pyramid: the web's `Cut` (`web/src/tiles/magnify.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cut {
    source: TileId,
    // The tile's top-left corner inside the source tile, less the margin, in source pixels.
    origin_x: i64,
    origin_y: i64,
    // The source pixels read along each side, margin included.
    size: usize,
    // 1 where the eight neighbors are read too.
    ring: u32,
    margin: usize,
    // Tile pixels per source pixel.
    scale: u32,
}

impl Cut {
    /// The cut for `tile` in a pyramid baked down to `max_native_zoom`.
    pub fn new(max_native_zoom: u32, tile: TileId) -> Self {
        let margin = if tile.z > max_native_zoom {
            MARGIN_PX
        } else {
            0
        };
        Self::with_margin(max_native_zoom, tile, margin)
    }

    /// The cut for `tile` with `margin` source pixels of the neighbors around it; any margin
    /// reads the eight neighbors, so it must stay under a tile.
    pub fn with_margin(max_native_zoom: u32, tile: TileId, margin: usize) -> Self {
        let magnified = tile.z > max_native_zoom;
        let source_zoom = if magnified { max_native_zoom } else { tile.z };
        let scale = 1_u32 << (tile.z - source_zoom);
        let source = TileId {
            z: source_zoom,
            x: tile.x / scale,
            y: tile.y / scale,
        };
        let span = TILE_SIZE / scale as usize;
        Self {
            source,
            origin_x: i64::from(tile.x - source.x * scale) * span as i64 - margin as i64,
            origin_y: i64::from(tile.y - source.y * scale) * span as i64 - margin as i64,
            size: span + 2 * margin,
            ring: u32::from(margin > 0),
            margin,
            scale,
        }
    }

    /// The source pixels around the tile, on each side.
    pub fn margin(&self) -> usize {
        self.margin
    }

    /// The source pixels along each side of the cut, margin included.
    pub fn size(&self) -> usize {
        self.size
    }

    /// Tile pixels per source pixel at ratio 1.
    pub fn scale(&self) -> u32 {
        self.scale
    }

    /// The source tiles read, row by row from the northwest; off the grid's edge is left out.
    pub fn sources(&self) -> Vec<Option<TileId>> {
        let ring = i64::from(self.ring);
        let tiles = 1_i64 << self.source.z;
        let mut sources = Vec::new();
        for row in -ring..=ring {
            for column in -ring..=ring {
                let tile_x = i64::from(self.source.x) + column;
                let tile_y = i64::from(self.source.y) + row;
                sources.push(
                    ((0..tiles).contains(&tile_x) && (0..tiles).contains(&tile_y)).then_some(
                        TileId {
                            z: self.source.z,
                            x: tile_x as u32,
                            y: tile_y as u32,
                        },
                    ),
                );
            }
        }
        sources
    }

    // One channel of the cut, premultiplied as a canvas holds it, from the sources in `sources()`
    // order; absent tiles are empty ground.
    pub(crate) fn assemble(&self, sources: &[Option<&[u8]>], channel: Channel) -> Vec<f32> {
        let side = 2 * self.ring as usize + 1;
        let mut patch = vec![0_f32; self.size * self.size];
        for (row, line) in patch.chunks_exact_mut(self.size).enumerate() {
            for (column, value) in line.iter_mut().enumerate() {
                let pixel_x =
                    self.origin_x + column as i64 + i64::from(self.ring) * TILE_SIZE as i64;
                let pixel_y = self.origin_y + row as i64 + i64::from(self.ring) * TILE_SIZE as i64;
                let (tile_column, tile_row) =
                    (pixel_x as usize / TILE_SIZE, pixel_y as usize / TILE_SIZE);
                if let Some(Some(pixels)) = sources.get(tile_row * side + tile_column) {
                    let pixel = ((pixel_y as usize % TILE_SIZE) * TILE_SIZE
                        + pixel_x as usize % TILE_SIZE)
                        * 4;
                    let alpha = f32::from(pixels[pixel + 3]);
                    *value = if channel == Channel::Alpha {
                        alpha
                    } else {
                        // a canvas keeps color premultiplied, rounded to bytes
                        (f32::from(pixels[pixel + channel.offset()]) * alpha / 255.0).round()
                    };
                }
            }
        }
        patch
    }
}

/// Decodes a baked value tile to 256x256 straight RGBA.
pub fn decode_webp(bytes: &[u8]) -> Result<Vec<u8>, DecodeError> {
    let invalid = |error: image_webp::DecodingError| DecodeError::Invalid(error.to_string());
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(bytes)).map_err(invalid)?;
    let (width, height) = decoder.dimensions();
    if (width as usize, height as usize) != (TILE_SIZE, TILE_SIZE) {
        return Err(DecodeError::Invalid(format!(
            "a value tile is {width}x{height}, not {TILE_SIZE}x{TILE_SIZE}"
        )));
    }
    let size = decoder
        .output_buffer_size()
        .ok_or_else(|| DecodeError::Invalid("a value tile too large to decode".to_owned()))?;
    let mut decoded = vec![0_u8; size];
    decoder.read_image(&mut decoded).map_err(invalid)?;
    if decoder.has_alpha() {
        Ok(decoded)
    } else {
        Ok(decoded
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[red, green, blue]| [red, green, blue, 255])
            .collect())
    }
}

// Mitchell-Netravali with B = C = 1/3, the cubic Chrome's canvas resamples with at high quality.
fn cubic(distance: f32) -> f32 {
    const B: f32 = 1.0 / 3.0;
    const C: f32 = 1.0 / 3.0;
    let x = distance.abs();
    if x < 1.0 {
        ((12.0 - 9.0 * B - 6.0 * C) * x * x * x + (-18.0 + 12.0 * B + 6.0 * C) * x * x + 6.0
            - 2.0 * B)
            / 6.0
    } else if x < 2.0 {
        ((-B - 6.0 * C) * x * x * x
            + (6.0 * B + 30.0 * C) * x * x
            + (-12.0 * B - 48.0 * C) * x
            + 8.0 * B
            + 24.0 * C)
            / 6.0
    } else {
        0.0
    }
}

// For each output pixel along one axis: the first of four source pixels read and their weights.
// Reads past the patch's edge repeat its edge pixel, folded into the weights of in-range pixels.
fn taps(output: usize, factor: f32, margin: usize, source: usize) -> Vec<(usize, [f32; 4])> {
    let last = source as i64 - 1;
    (0..output)
        .map(|index| {
            let center = (index as f32 + 0.5) / factor + margin as f32 - 0.5;
            let first = center.floor() as i64 - 1;
            let start = first.clamp(0, (last - 3).max(0));
            let mut weights = [0_f32; 4];
            for tap in 0..4 {
                let read = (first + tap).clamp(0, last);
                weights[(read - start).clamp(0, 3) as usize] +=
                    cubic(center - (first + tap) as f32);
            }
            let sum: f32 = weights.iter().sum();
            (start as usize, weights.map(|weight| weight / sum))
        })
        .collect()
}

// Resamples one channel of the patch to `output` pixels a side, rounded to bytes as the stage
// canvas stores them.
fn resample(patch: &[f32], cut: &Cut, ratio: u32, output: usize) -> Vec<f32> {
    let factor = (cut.scale * ratio) as f32;
    if factor == 1.0 {
        return patch.to_vec();
    }
    let along = taps(output, factor, cut.margin, cut.size);
    let mut rows = vec![0_f32; cut.size * output];
    for (source_row, line) in patch.chunks_exact(cut.size).enumerate() {
        let out = &mut rows[source_row * output..(source_row + 1) * output];
        for (value, (start, weights)) in out.iter_mut().zip(&along) {
            let read = &line[*start..*start + 4];
            *value = read[0] * weights[0]
                + read[1] * weights[1]
                + read[2] * weights[2]
                + read[3] * weights[3];
        }
    }
    let mut resampled = vec![0_f32; output * output];
    for (row, (start, weights)) in along.iter().enumerate() {
        let out = &mut resampled[row * output..(row + 1) * output];
        let reads: [&[f32]; 4] =
            std::array::from_fn(|tap| &rows[(start + tap) * output..(start + tap + 1) * output]);
        for (column, value) in out.iter_mut().enumerate() {
            *value = (reads[0][column] * weights[0]
                + reads[1][column] * weights[1]
                + reads[2][column] * weights[2]
                + reads[3][column] * weights[3])
                .round()
                .clamp(0.0, 255.0);
        }
    }
    resampled
}

/// The cut's `channels` resampled onto a `256 * ratio` square tile and read back as WebGL reads
/// the stage canvas: color un-premultiplied, every channel on 0..1, row by row.
///
/// `sources` are the decoded tiles of `cut.sources()`, in that order; None where every one is absent.
pub(crate) fn read_back(
    cut: &Cut,
    sources: &[Option<&[u8]>],
    channels: &[Channel],
    ratio: u32,
) -> Option<Vec<Vec<f32>>> {
    if sources.iter().all(Option::is_none) {
        return None;
    }
    let output = TILE_SIZE * ratio as usize;
    let opacity = resample(&cut.assemble(sources, Channel::Alpha), cut, ratio, output);
    Some(
        channels
            .iter()
            .map(|&channel| {
                if channel == Channel::Alpha {
                    opacity.iter().map(|alpha| alpha / 255.0).collect()
                } else {
                    let plane = resample(&cut.assemble(sources, channel), cut, ratio, output);
                    plane
                        .iter()
                        .zip(&opacity)
                        .map(|(&value, &alpha)| {
                            if alpha == 0.0 {
                                0.0
                            } else {
                                (value * 255.0 / alpha).round().min(255.0) / 255.0
                            }
                        })
                        .collect()
                }
            })
            .collect(),
    )
}

/// Draws one wash tile: `sources` are the decoded tiles of `cut.sources()`, in that order.
///
/// Returns `256 * ratio` square straight RGBA, or None where every source is absent.
pub fn draw_wash(cut: &Cut, sources: &[Option<&[u8]>], ramp: &Ramp, ratio: u32) -> Option<Vec<u8>> {
    if sources.iter().all(Option::is_none) {
        return None;
    }
    let output = TILE_SIZE * ratio as usize;
    let mut channels = vec![ramp.alpha, ramp.value];
    channels.extend(ramp.relief);
    channels.dedup();
    let mut planes: Vec<(Channel, Vec<f32>)> = Vec::new();
    for channel in [Channel::Alpha, Channel::Red, Channel::Green, Channel::Blue] {
        if channel == Channel::Alpha || channels.contains(&channel) {
            let patch = cut.assemble(sources, channel);
            planes.push((channel, resample(&patch, cut, ratio, output)));
        }
    }
    let plane = |channel: Channel| -> &[f32] {
        &planes
            .iter()
            .find(|(kept, _)| *kept == channel)
            .expect("every channel the ramp reads is resampled")
            .1
    };
    let stops = ramp.unit_stops();
    let opacity = plane(Channel::Alpha);
    // A color channel as WebGL reads the canvas: un-premultiplied, back on 0..1.
    let read = |channel: Channel, pixel: usize| -> f32 {
        let alpha = opacity[pixel];
        if channel == Channel::Alpha {
            alpha / 255.0
        } else if alpha == 0.0 {
            0.0
        } else {
            (plane(channel)[pixel] * 255.0 / alpha).round().min(255.0) / 255.0
        }
    };
    let mut pixels = vec![0_u8; output * output * 4];
    for (pixel, out) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let alpha = ramp.max_alpha
            * (read(ramp.alpha, pixel) / ramp.alpha_full)
                .clamp(0.0, 1.0)
                .powf(ramp.alpha_curve);
        if alpha <= 0.0 {
            continue;
        }
        let mut tint = color_along(&stops, read(ramp.value, pixel) / ramp.value_full);
        if let Some(relief) = ramp.relief {
            let shading = read(relief, pixel) * ramp.relief_scale;
            tint = tint.map(|component| component * shading);
        }
        for (byte, component) in out.iter_mut().zip(tint) {
            *byte = (component.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
        out[3] = (alpha * 255.0).round() as u8;
    }
    Some(pixels)
}

/// Whether `tile` overlaps any of `bounds` (south, west, north, east in degrees).
pub fn tile_overlaps(tile: TileId, bounds: &[[f64; 4]]) -> bool {
    let tiles = f64::from(1_u32 << tile.z);
    let column = |lng: f64| (lng + 180.0) / 360.0 * tiles;
    let row = |lat: f64| {
        let radians = lat.to_radians();
        (1.0 - (radians.tan() + 1.0 / radians.cos()).ln() / std::f64::consts::PI) / 2.0 * tiles
    };
    let (x, y) = (f64::from(tile.x), f64::from(tile.y));
    bounds.iter().any(|&[south, west, north, east]| {
        x + 1.0 > column(west) && x < column(east) && y + 1.0 > row(north) && y < row(south)
    })
}
