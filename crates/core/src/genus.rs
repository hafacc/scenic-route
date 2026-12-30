//! The genus wash: hue from the genus field, shape from the canopy, sidewalks drawn through it.
//!
//! A port of `web/src/tiles/genus.ts`, whose fragment shader runs here per pixel at single
//! precision: the four packed genus layers and the canopy are resampled as the canopy wash
//! resamples them ([`read_back`]), and the sidewalks are stroked into a mask as `strokeStreets` in
//! `web/src/tiles/street-score.ts` strokes them on a canvas.

use tiny_skia::{LineCap, LineJoin, Path, PathBuilder, Stroke, Transform};

use crate::raster::{fill_shapes, outline};

use crate::mvt::{project_x, project_y};
use crate::street_score::{
    LEVEL_BITS, STREET_LEVELS, piece_level, street_width, tile_meters_per_pixel,
};
use crate::wash::{Channel, color_along, read_back};
use crate::{Cut, StreetSegment, TILE_SIZE, Theme, TileId, canopy_ramp};

/// The finest level the genus field is baked at; deeper tiles are magnified from it.
pub const GENUS_MAX_NATIVE_ZOOM: u32 = 14;

/// The coarsest level the genus field is baked at.
pub const GENUS_MIN_ZOOM: u32 = 9;

/// The genus field's packed layers, three genera each in red, green and blue.
pub const GENUS_LAYERS: usize = 4;

/// The genera the wash tells apart: ten named by rank, then "Other" (id 11) last.
pub const GENUS_COUNT: usize = 12;

/// Every genus enabled, as [`draw_genus`]'s mask takes them.
pub const ALL_GENERA: u16 = (1 << GENUS_COUNT) - 1;

/// Below this tile zoom a sidewalk is a hairline, so the wash draws none.
pub const GENUS_MIN_STREET_ZOOM: u32 = 13;

/// The genus id of canopy no inventory names, the legend's "Other / unmapped".
pub const OTHER_GENUS_ID: usize = 11;

/// The genus palette as `0xRRGGBB` (web/src/tree-cover/genus.ts `GENUS_HEX`), one for both
/// themes; the last is canopy no inventory names. The genus and pollen washes both draw with it.
pub const GENUS_PALETTE: [u32; GENUS_COUNT] = [
    0xd42a45, 0xf99d38, 0xf4cf1f, 0x779c12, 0x0f8a5c, 0x52e0cf, 0x1580c2, 0x8fb6ff, 0xa56ee8,
    0x8e2a94, 0xff86b7, 0x8ea889,
];

// The shader's constants.
const GENUS_FULL: f32 = 0.1;
// Below this much named cover the hue falls to "Other", so parks and gaps read as sage.
const THIN: f32 = 0.12;
const PALE: f32 = 0.25;
const DEEP_LIGHT: f32 = 0.92;
const DEEP_DARK: f32 = 1.0;
// A floor on a sidewalk's shade, so a thin line still carries its hue.
const LINE_LIFT: f32 = 0.35;

// Stronger than the canopy ramp's, so the basemap's beige doesn't brown the hues (`GENUS_MAX_ALPHA`).
fn genus_max_alpha(theme: Theme) -> f32 {
    match theme {
        Theme::Light => 0.75,
        Theme::Dark => 0.64,
    }
}

/// How much a road line's alpha is scaled over the ramp's, per theme (`ROAD_OPACITY`).
fn road_opacity(theme: Theme) -> f32 {
    match theme {
        Theme::Light => 1.2,
        Theme::Dark => 0.9,
    }
}

// Linear light, so a blend of two hues doesn't darken between them; computed as the web does, in
// doubles, then held at single precision.
fn linear_palette() -> [[f32; 3]; GENUS_COUNT] {
    GENUS_PALETTE.map(|color| {
        let [_, red, green, blue] = color.to_be_bytes();
        [red, green, blue].map(|channel| libm::pow(f64::from(channel) / 255.0, 2.2) as f32)
    })
}

// Left is CSCL's l_ side (the first density byte); y runs south, so its normal is (ty, -tx).
// Tangents skip coincident neighbors, since vertices can sit closer than the 0.1 m quantum.
fn left_normals(xs: &[f64], ys: &[f64]) -> Vec<(f64, f64)> {
    let count = xs.len();
    let same = |left: usize, right: usize| xs[left] == xs[right] && ys[left] == ys[right];
    (0..count)
        .map(|vertex| {
            let mut back = vertex;
            while back > 0 && same(back, vertex) {
                back -= 1;
            }
            let mut ahead = vertex;
            while ahead + 1 < count && same(ahead, vertex) {
                ahead += 1;
            }
            let tangent_x = xs[ahead] - xs[back];
            let tangent_y = ys[ahead] - ys[back];
            // A fully collapsed vertex gets no side rather than a NaN.
            let length = crate::js::js_hypot(tangent_x, tangent_y);
            let length = if length == 0.0 { 1.0 } else { length };
            (tangent_y / length, -tangent_x / length)
        })
        .collect()
}

/// Strokes the sidewalks reaching `tile` into a `256 * ratio` square, one path per density level
/// in the color `colors(level)` (straight RGBA), as `strokeStreets` strokes them on a canvas:
/// butt ends, round joins, each level over the ones before, multisampled as Chrome draws them. Returns premultiplied
/// RGBA, or None where nothing reached the tile.
pub(crate) fn stroke_streets(
    tile: TileId,
    segments: &[&StreetSegment],
    ratio: u32,
    colors: impl Fn(usize) -> [u8; 4],
) -> Option<Vec<u8>> {
    let tile_size = TILE_SIZE as f64;
    let origin_x = f64::from(tile.x) * tile_size;
    let origin_y = f64::from(tile.y) * tile_size;
    let width = street_width(f64::from(tile.z));
    let meters_per_pixel = tile_meters_per_pixel(tile);
    let mut paths: Vec<Option<PathBuilder>> = (0..STREET_LEVELS).map(|_| None).collect();
    for segment in segments {
        // Skip paths the routing graph dropped: a green line is an offer to walk there.
        if segment.stranded {
            continue;
        }
        // Sidewalks ~14 m apart are one pixel at z13, so the offset is floored at a stroke width.
        let offset_px = if segment.offset_meters > 0.0 {
            (segment.offset_meters / meters_per_pixel).max(width)
        } else {
            0.0
        };
        let margin = width + offset_px;
        let xs: Vec<f64> = segment
            .lngs
            .iter()
            .map(|&lng| project_x(lng, tile.z) - origin_x)
            .collect();
        let ys: Vec<f64> = segment
            .lats
            .iter()
            .map(|&lat| project_y(lat, tile.z) - origin_y)
            .collect();
        let (left, right) = xs
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), &x| {
                (low.min(x), high.max(x))
            });
        let (low, high) = ys
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), &y| {
                (low.min(y), high.max(y))
            });
        // A segment can cross the tile between two outside vertices, so test its box.
        if right < -margin
            || left > tile_size + margin
            || high < -margin
            || low > tile_size + margin
        {
            continue;
        }
        let normals = left_normals(&xs, &ys);
        // A path or boardwalk has no offset, and its two densities are the same sample.
        let sides = if segment.offset_meters > 0.0 { 2 } else { 1 };
        for side in 0..sides {
            let away = if side == 0 { offset_px } else { -offset_px };
            let at = |vertex: usize| {
                (
                    (xs[vertex] + away * normals[vertex].0) as f32,
                    (ys[vertex] + away * normals[vertex].1) as f32,
                )
            };
            let mut run = 0;
            for piece in 0..xs.len().saturating_sub(1) {
                let level = piece_level(&segment.densities, piece, side);
                if level == 0 {
                    run = 0;
                    continue;
                }
                let path = paths[level].get_or_insert_with(PathBuilder::new);
                if level != run {
                    let (x, y) = at(piece);
                    path.move_to(x, y);
                }
                let (x, y) = at(piece + 1);
                path.line_to(x, y);
                run = level;
            }
        }
    }
    if paths.iter().all(Option::is_none) {
        return None;
    }
    let side = (TILE_SIZE * ratio as usize) as u32;
    let stroke = Stroke {
        width: width as f32,
        line_cap: LineCap::Butt,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let shapes: Vec<(Path, [u8; 4])> = paths
        .into_iter()
        .enumerate()
        .filter_map(|(level, builder)| {
            let outline = outline(&builder?.finish()?, &stroke, ratio as f32)?;
            Some((outline, colors(level)))
        })
        .collect();
    fill_shapes(
        side,
        &shapes,
        Transform::from_scale(ratio as f32, ratio as f32),
    )
}

// The canopy ramp's opacity curve, so the wash keeps the canopy's shape.
struct RampAlpha {
    alpha_full: f32,
    alpha_curve: f32,
    max_alpha: f32,
    value_full: f32,
}

impl RampAlpha {
    fn of(&self, value: f32) -> f32 {
        self.max_alpha
            * (value / self.alpha_full)
                .clamp(0.0, 1.0)
                .powf(self.alpha_curve)
    }
}

fn shade(hue: [f32; 3], level: f32, dark: bool) -> [f32; 3] {
    let base = if dark { 0.12 } else { 1.0 };
    let deep = if dark { DEEP_DARK } else { DEEP_LIGHT };
    hue.map(|channel| {
        let sparse = channel + (base - channel) * PALE;
        let dense = channel * deep;
        (sparse + (dense - sparse) * level).clamp(0.0, 1.0)
    })
}

// The hue of the genera enabled at a pixel, and their share of its cover; None where none shows.
fn genus_hue(
    fields: &[Option<Vec<Vec<f32>>>],
    pixel: usize,
    enabled: u16,
    palette: &[[f32; 3]; GENUS_COUNT],
) -> Option<([f32; 3], f32)> {
    let mut amount = [0_f32; GENUS_COUNT];
    let mut named = 0.0;
    for (layer, field) in fields.iter().enumerate() {
        let Some(planes) = field else { continue };
        for (channel, plane) in planes.iter().enumerate() {
            let root = plane[pixel];
            // Baked square-rooted.
            let value = root * root / GENUS_FULL;
            amount[layer * 3 + channel] = value;
            named += value;
        }
    }
    amount[OTHER_GENUS_ID] += (THIN - named).max(0.0);
    let mut present = 0.0;
    let mut shown = 0.0;
    let mut weight = 0.0;
    let mut mixed = [0_f32; 3];
    for (id, &value) in amount.iter().enumerate() {
        present += value;
        if enabled & (1 << id) == 0 {
            continue;
        }
        shown += value;
        // The fourth power, so an area takes its leading genus's clean hue and blends only at a border.
        let squared = value * value;
        let share = squared * squared;
        for (sum, channel) in mixed.iter_mut().zip(palette[id]) {
            *sum += channel * share;
        }
        weight += share;
    }
    (weight > 0.0).then(|| {
        let hue = mixed.map(|sum| (sum / weight).powf(1.0 / 2.2));
        (hue, shown / present)
    })
}

/// Draws one genus wash tile, `256 * ratio` square straight RGBA, or None where the canopy is
/// absent (the wash takes its shape from it).
///
/// `layers` holds, per packed layer, the decoded tiles of
/// `Cut::new(GENUS_MAX_NATIVE_ZOOM, tile).sources()`; `canopy` those of the canopy's cut at its own
/// finest level. `streets` are the sidewalks around the tile (see [`crate::sidewalk_margin`]),
/// drawn only from [`GENUS_MIN_STREET_ZOOM`]. `enabled` has bit `id` set for each genus shown
/// ([`ALL_GENERA`] for all): a genus toggled off takes its share of the cover with it. `plain`
/// draws every tree in the canopy ramp's own colors and opacity instead, reading neither `layers`
/// nor `enabled`.
#[allow(clippy::too_many_arguments)]
pub fn draw_genus(
    tile: TileId,
    layers: &[Vec<Option<&[u8]>>],
    canopy: &[Option<&[u8]>],
    streets: &[&StreetSegment],
    theme: Theme,
    enabled: u16,
    plain: bool,
    ratio: u32,
) -> Option<Vec<u8>> {
    let canopy_cut = Cut::new(crate::CANOPY_MAX_NATIVE_ZOOM, tile);
    let cover = read_back(&canopy_cut, canopy, &[Channel::Alpha], ratio)?.remove(0);
    let genus_cut = Cut::new(GENUS_MAX_NATIVE_ZOOM, tile);
    let fields: Vec<Option<Vec<Vec<f32>>>> = layers
        .iter()
        .map(|sources| {
            read_back(
                &genus_cut,
                sources,
                &[Channel::Red, Channel::Green, Channel::Blue],
                ratio,
            )
        })
        .collect();
    let mask = if tile.z >= GENUS_MIN_STREET_ZOOM && !streets.is_empty() {
        stroke_streets(tile, streets, ratio, |level| {
            [(level << LEVEL_BITS) as u8, 0, 0, 255]
        })
    } else {
        None
    };
    let ramp = canopy_ramp(theme);
    let stops = ramp.unit_stops();
    let ramp = RampAlpha {
        alpha_full: ramp.alpha_full,
        alpha_curve: ramp.alpha_curve,
        max_alpha: if plain {
            ramp.max_alpha
        } else {
            genus_max_alpha(theme)
        },
        value_full: ramp.value_full,
    };
    let dark = theme == Theme::Dark;
    let road = road_opacity(theme);
    let palette = linear_palette();
    let output = TILE_SIZE * ratio as usize;
    let mut pixels = vec![0_u8; output * output * 4];
    for (pixel, out) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        // Bare ground with no sidewalk over it draws nothing, whatever the genus.
        let street = mask.as_ref().map_or(0, |mask| mask[pixel * 4 + 3]);
        if cover[pixel] == 0.0 && street == 0 {
            continue;
        }
        let shown = if plain {
            Some(([0.0; 3], 1.0))
        } else {
            genus_hue(&fields, pixel, enabled, &palette)
        };
        let Some((hue, kept)) = shown else { continue };
        let canopy_alpha = ramp.of(cover[pixel]);
        let level = canopy_alpha / ramp.max_alpha;
        let alpha = canopy_alpha * kept;
        let tint = if plain {
            color_along(&stops, cover[pixel] / ramp.value_full)
        } else {
            shade(hue, level, dark)
        };
        let mut color = [tint[0] * alpha, tint[1] * alpha, tint[2] * alpha, alpha];
        if let Some(mask) = &mask {
            let street_alpha = f32::from(mask[pixel * 4 + 3]) / 255.0;
            if street_alpha > 0.0 {
                // Read back un-premultiplied, as WebGL reads the canvas.
                let red = (f32::from(mask[pixel * 4]) * 255.0 / f32::from(mask[pixel * 4 + 3]))
                    .round()
                    .min(255.0)
                    / 255.0;
                // The level's midpoint, as the canopy map strokes it.
                let line_cover = red + 4.0 / 255.0;
                let line_alpha = (ramp.of(line_cover) * road).min(1.0) * street_alpha * kept;
                let line_level = (line_cover / ramp.value_full).clamp(0.0, 1.0);
                let line = if plain {
                    color_along(&stops, line_level)
                } else {
                    shade(hue, LINE_LIFT + (1.0 - LINE_LIFT) * line_level, dark)
                };
                for (channel, value) in color.iter_mut().enumerate() {
                    let over = if channel == 3 { 1.0 } else { line[channel] };
                    *value = over * line_alpha + *value * (1.0 - line_alpha);
                }
            }
        }
        *out = straight(color);
    }
    Some(pixels)
}

/// Premultiplied color on 0..1 as a framebuffer stores it, then un-premultiplied to straight
/// bytes as the canvas hands it back.
pub(crate) fn straight(color: [f32; 4]) -> [u8; 4] {
    let bytes = color.map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u32);
    let alpha = bytes[3];
    if alpha == 0 {
        return [0; 4];
    }
    let unmultiply = |value: u32| ((value * 255 + alpha / 2) / alpha).min(255) as u8;
    [
        unmultiply(bytes[0]),
        unmultiply(bytes[1]),
        unmultiply(bytes[2]),
        alpha as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_palette_is_linear_light() {
        let palette = linear_palette();
        assert_eq!(palette.len(), GENUS_COUNT);
        // #d42a45's red, 212/255, to the 2.2.
        assert!((palette[0][0] - 0.666_12).abs() < 1e-4);
    }

    #[test]
    fn straight_bytes_round_trip() {
        assert_eq!(straight([0.0, 0.0, 0.0, 0.0]), [0; 4]);
        assert_eq!(straight([0.5, 0.25, 0.0, 0.5]), [255, 128, 0, 128]);
    }

    #[test]
    fn no_canopy_draws_nothing() {
        let tile = TileId {
            z: 15,
            x: 9651,
            y: 12311,
        };
        let empty: Vec<Option<&[u8]>> = vec![None; 9];
        assert_eq!(
            draw_genus(tile, &[], &empty, &[], Theme::Light, ALL_GENERA, false, 1),
            None
        );
    }
}
