//! The commercial wash: low-rise shopping streets as soft translucent bands.
//!
//! A port of `web/src/tiles/commercial.ts` and its `soft-edge.ts`: each street chunk's CMRC
//! signals gate its segments, which are stroked opaque as one union, blurred, and composited at
//! [`BAND_OPACITY`].

use tiny_skia::{LineCap, LineJoin, PathBuilder, Stroke, Transform};

use crate::mvt::{project_x, project_y};
use crate::raster::{fill_shapes, outline};
use crate::street_score::tile_meters_per_pixel;
use crate::{DecodeError, StreetSegment, Theme, TileId};

const MAGIC: &[u8; 4] = b"CMRC";
const FORMAT: u16 = 1;
const BYTES_PER_SEGMENT: usize = 3;
// An Open Street sample or a dining or outdoor-seating point snapped to the segment.
const FLAG_OPEN_STREET: u8 = 1;
const FLAG_SEATING: u8 = 2;
// Share of fronting lots that must be commercial.
const COMMERCIAL_FRACTION: f64 = 0.5;
// The largest median roof height; the 255 "no buildings" sentinel fails it too.
const LOW_RISE_METERS: u8 = 25;

/// The bands' opacity, lower than a thin line's since fat bands overlap at corners.
pub const BAND_OPACITY: f64 = 0.45;

// A 12 m road plus most of the 30 m lots each side, floored so the overview keeps its bands.
const BAND_METERS: f64 = 50.0;
const MIN_BAND_PX: f64 = 4.0;
const BLUR_FRACTION: f64 = 0.18;
const MAX_BLUR_PX: f64 = 5.0;
// About three times the widest blur, so geometry past the tile's edge feeds the blur.
const BLUR_PAD: f64 = 15.0;
const TILE_PIXELS: f64 = 256.0;
// The street chunks' zoom; below it the band is at its floor and neighbors are skipped.
const CHUNK_ZOOM: u32 = 12;

/// The light and dark band colors as RGB (web/src/overlays/colors.ts `COMMERCIAL_COLOR`).
pub fn commercial_color(theme: Theme) -> [u8; 3] {
    match theme {
        Theme::Light => [0x8e, 0x3e, 0xae],
        Theme::Dark => [0xc2, 0x8b, 0xdb],
    }
}

/// Which of a street chunk's segments are commercial: decodes the chunk's sibling CMRC v1 file
/// and gates each segment, index-aligned with the chunk's; a file whose count disagrees with
/// `segment_count` passes none.
pub fn commercial_segments(bytes: &[u8], segment_count: usize) -> Result<Vec<bool>, DecodeError> {
    if bytes.get(..4) != Some(MAGIC.as_slice()) {
        return Err(DecodeError::BadMagic { expected: "CMRC" });
    }
    let truncated = DecodeError::Truncated {
        what: "commercial chunk",
    };
    let header = bytes.get(4..12).ok_or(truncated.clone())?;
    let version = u16::from_le_bytes([header[0], header[1]]);
    if version != FORMAT {
        return Err(DecodeError::UnsupportedVersion {
            format: "commercial chunk",
            found: u32::from(version),
            supported: u32::from(FORMAT),
        });
    }
    let offset = usize::from(u16::from_le_bytes([header[2], header[3]]));
    let count = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    let signals = bytes
        .get(offset..offset + count * BYTES_PER_SEGMENT)
        .ok_or(truncated)?;
    if count != segment_count {
        return Ok(vec![false; segment_count]);
    }
    Ok(signals
        .as_chunks::<BYTES_PER_SEGMENT>()
        .0
        .iter()
        .map(|&[fraction, height, flags]| {
            f64::from(fraction) / 255.0 >= COMMERCIAL_FRACTION
                && height <= LOW_RISE_METERS
                && flags & (FLAG_OPEN_STREET | FLAG_SEATING) != 0
        })
        .collect())
}

/// The band's width in tile px.
pub fn commercial_band_width(tile: TileId) -> f64 {
    MIN_BAND_PX.max(BAND_METERS / tile_meters_per_pixel(tile))
}

/// How far past a tile's edge, in px, a neighbor chunk's band can reach into it; read the chunks
/// of [`crate::chunks_around`] with it. Below z12 neighbors are skipped, leaving a 3 px seam.
pub fn commercial_margin(tile: TileId) -> f64 {
    if tile.z < CHUNK_ZOOM {
        0.0
    } else {
        commercial_band_width(tile) + BLUR_PAD
    }
}

// A separable Gaussian of standard deviation `sigma` over a `side` square of alpha, reaching
// three deviations, with nothing past the edges; only the `crop` square `offset` in from the
// top-left is returned.
fn gaussian_blur(alpha: &[f32], side: usize, sigma: f64, offset: usize, crop: usize) -> Vec<f32> {
    let reach = (3.0 * sigma).ceil() as usize;
    let weights: Vec<f32> = (0..=2 * reach)
        .map(|index| {
            let distance = index as f64 - reach as f64;
            (-(distance * distance) / (2.0 * sigma * sigma)).exp()
        })
        .map(|weight| weight as f32)
        .collect();
    let total: f32 = weights.iter().sum();
    let weights: Vec<f32> = weights.iter().map(|weight| weight / total).collect();
    // Across every row, kept to the crop's columns; a row padded by `reach` empty pixels a side.
    let mut across = vec![0_f32; side * crop];
    let mut padded_row = vec![0_f32; side + 2 * reach];
    for (row, out) in alpha.chunks_exact(side).zip(across.chunks_exact_mut(crop)) {
        if row.iter().all(|&value| value == 0.0) {
            continue;
        }
        padded_row[reach..reach + side].copy_from_slice(row);
        for (tap, &weight) in weights.iter().enumerate() {
            let source = &padded_row[offset + tap..offset + tap + crop];
            for (sum, &value) in out.iter_mut().zip(source) {
                *sum += weight * value;
            }
        }
    }
    let mut blurred = vec![0_f32; crop * crop];
    for (row, out) in blurred.chunks_exact_mut(crop).enumerate() {
        for (tap, &weight) in weights.iter().enumerate() {
            let Some(source_row) = (offset + row + tap).checked_sub(reach) else {
                continue;
            };
            if source_row >= side {
                break;
            }
            let source = &across[source_row * crop..][..crop];
            for (sum, &value) in out.iter_mut().zip(source) {
                *sum += weight * value;
            }
        }
    }
    blurred
}

/// Draws one commercial wash tile from the commercial segments of every chunk around it (as
/// [`commercial_margin`] finds them): `256 * ratio` square straight RGBA, or None where no band
/// comes near the tile.
pub fn draw_commercial(
    tile: TileId,
    segments: &[&StreetSegment],
    theme: Theme,
    ratio: u32,
) -> Option<Vec<u8>> {
    let origin_x = f64::from(tile.x) * TILE_PIXELS;
    let origin_y = f64::from(tile.y) * TILE_PIXELS;
    let width = commercial_band_width(tile);
    let margin = width + BLUR_PAD;
    let mut builder = PathBuilder::new();
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for segment in segments {
        xs.clear();
        ys.clear();
        xs.extend(
            segment
                .lngs
                .iter()
                .map(|&lng| project_x(lng, tile.z) - origin_x),
        );
        ys.extend(
            segment
                .lats
                .iter()
                .map(|&lat| project_y(lat, tile.z) - origin_y),
        );
        let (Some(left), Some(right)) = (
            xs.iter().copied().reduce(f64::min),
            xs.iter().copied().reduce(f64::max),
        ) else {
            continue;
        };
        let low = ys.iter().copied().fold(f64::INFINITY, f64::min);
        let high = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        // A segment can cross the tile between two outside vertices, so test its box.
        if right < -margin
            || left > TILE_PIXELS + margin
            || high < -margin
            || low > TILE_PIXELS + margin
        {
            continue;
        }
        builder.move_to(xs[0] as f32, ys[0] as f32);
        for (&x, &y) in xs.iter().zip(&ys).skip(1) {
            builder.line_to(x as f32, y as f32);
        }
    }
    let path = builder.finish()?;
    let stroke = Stroke {
        width: width as f32,
        line_cap: LineCap::Square,
        line_join: LineJoin::Miter,
        ..Stroke::default()
    };
    let scale = f64::from(ratio);
    let shape = outline(&path, &stroke, ratio as f32)?;
    let padded = ((TILE_PIXELS + 2.0 * BLUR_PAD) * scale).round() as usize;
    let pad = (BLUR_PAD * scale) as f32;
    let transform = Transform::from_row(ratio as f32, 0.0, 0.0, ratio as f32, pad, pad);
    let mask = fill_shapes(padded as u32, &[(shape, [0, 0, 0, 255])], transform)?;
    let alpha: Vec<f32> = mask
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| f32::from(pixel[3]))
        .collect();
    let side = TILE_PIXELS as usize * ratio as usize;
    let offset = (BLUR_PAD * scale) as usize;
    let blurred = gaussian_blur(
        &alpha,
        padded,
        MAX_BLUR_PX.min(width * BLUR_FRACTION) * scale,
        offset,
        side,
    );
    let [red, green, blue] = commercial_color(theme);
    let mut pixels = vec![0_u8; side * side * 4];
    for (out, &value) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(&blurred) {
        let alpha = (f64::from(value.round()) * BAND_OPACITY).round() as u8;
        if alpha > 0 {
            *out = [red, green, blue, alpha];
        }
    }
    Some(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signals(rows: &[[u8; 3]]) -> Vec<u8> {
        let mut bytes = b"CMRC".to_vec();
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&12_u16.to_le_bytes());
        bytes.extend_from_slice(&(rows.len() as u32).to_le_bytes());
        bytes.extend(rows.iter().flatten());
        bytes
    }

    #[test]
    fn the_gate_wants_commercial_low_rise_and_a_sign_of_life() {
        let bytes = signals(&[
            [200, 10, 1],
            [200, 10, 0],
            [100, 10, 2],
            [200, 30, 2],
            [128, 25, 3],
        ]);
        assert_eq!(
            commercial_segments(&bytes, 5),
            Ok(vec![true, false, false, false, true])
        );
        // A chunk out of step with its signals passes nothing.
        assert_eq!(commercial_segments(&bytes, 4), Ok(vec![false; 4]));
        assert!(commercial_segments(&bytes[..15], 5).is_err());
    }

    #[test]
    fn the_band_has_a_floor() {
        let overview = TileId {
            z: 10,
            x: 301,
            y: 385,
        };
        assert_eq!(commercial_band_width(overview), MIN_BAND_PX);
        assert_eq!(commercial_margin(overview), 0.0);
        let street = TileId {
            z: 16,
            x: 19_299,
            y: 24_629,
        };
        assert!((commercial_band_width(street) - 27.5).abs() < 0.5);
    }
}
