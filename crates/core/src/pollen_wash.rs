//! The pollen wash: hue says which tree, strength how much, leaned downwind by the hour's wind.
//!
//! A port of the fragment shader in web/src/tiles/pollen.ts to the CPU, sampling the patch the way
//! the GPU's bilinear filter does, and of the params components/pollen-layer.svelte builds.

use crate::genus::GENUS_PALETTE;
use crate::pollen::{DISPLAY_FULL, PollenTable, SLOTS, full_scale};
use crate::pollen_wind::{FAN_DEGREES, TAP_METERS, Tail, Wind, tail_weight};
use crate::wash::{Channel, Cut, TILE_SIZE, Theme, TileId};

/// The finest level the pollen field is baked at; deeper tiles are magnified from it.
pub const POLLEN_MAX_NATIVE_ZOOM: u32 = 14;

/// The coarsest level the pollen field is baked at.
pub const POLLEN_MIN_ZOOM: u32 = 9;

/// The packed pollen-field tiles at each position, three slots each in red, green and blue.
pub const POLLEN_LAYERS: usize = 4;

const SLOTS_PER_LAYER: usize = 3;
/// The genus palette index the unnamed canopy is drawn in.
pub const UNNAMED_COLOR: usize = 11;
// The opacity a full-strength pixel reaches, above the canopy ramp's so the hues carry.
const LIGHT_ALPHA: f32 = 0.85;
const DARK_ALPHA: f32 = 0.8;
// The tail reaches 300 m upwind; under z12 that is a few pixels and it is skipped.
const TAIL_METERS: f64 = 300.0;
const TAIL_MIN_ZOOM: u32 = 12;
const MAX_MARGIN: f64 = 48.0;
const EARTH_CIRCUMFERENCE: f64 = 40_075_016.686;
// The genus wash's ramp, less washed out and less darkened.
const PALE: f32 = 0.25;
const DEEP_LIGHT: f32 = 0.92;
const DEEP_DARK: f32 = 1.15;

/// What a pollen tile draws with: the web's `PollenParams` less the URL.
#[derive(Clone, Debug, PartialEq)]
pub struct PollenLook {
    /// Per slot 0..11: flowering state times on; slot 11 the unnamed canopy's weighted mix.
    pub levels: [f64; SLOTS],
    /// Per slot, a genus palette index.
    pub colors: [usize; SLOTS],
    /// The hour's wind, which leans the pollen downwind; None draws the round core alone.
    pub wind: Option<Wind>,
}

impl PollenLook {
    /// The packed layers holding a nonzero level, the only ones read; none draws nothing.
    pub fn layers(&self) -> Vec<usize> {
        (0..POLLEN_LAYERS)
            .filter(|layer| {
                self.levels[layer * SLOTS_PER_LAYER..(layer + 1) * SLOTS_PER_LAYER]
                    .iter()
                    .any(|&level| level > 0.0)
            })
            .collect()
    }
}

/// Each slot's genus palette index, slot 11 and unnamed slots the unnamed canopy's sage.
pub fn slot_colors(table: &PollenTable) -> [usize; SLOTS] {
    let mut colors = [UNNAMED_COLOR; SLOTS];
    for slot in &table.slots {
        if let Some(color) = colors.get_mut(slot.slot) {
            *color = slot.color;
        }
    }
    colors
}

// Source pixels per meter at the tile's middle latitude, in the zoom its source tiles are cut from.
fn source_pixels_per_meter(tile: TileId) -> f64 {
    let source_zoom = tile.z.min(POLLEN_MAX_NATIVE_ZOOM);
    let rows = libm::exp2(f64::from(tile.z));
    let latitude = libm::atan(libm::sinh(
        std::f64::consts::PI * (1.0 - (2.0 * (f64::from(tile.y) + 0.5)) / rows),
    ));
    let meters_per_pixel = (EARTH_CIRCUMFERENCE * libm::cos(latitude))
        / (TILE_SIZE as f64 * libm::exp2(f64::from(source_zoom)));
    1.0 / meters_per_pixel
}

/// The cut a pollen tile reads: from z12 up, wide enough for the tail whatever the hour's wind.
pub fn pollen_cut(tile: TileId) -> Cut {
    let margin = if tile.z < TAIL_MIN_ZOOM {
        0
    } else {
        MAX_MARGIN.min((TAIL_METERS * source_pixels_per_meter(tile)).ceil()) as usize
    };
    Cut::with_margin(POLLEN_MAX_NATIVE_ZOOM, tile, margin)
}

// A GLSL constant as the web writes it, to seven decimals.
fn glsl(value: f64) -> f32 {
    ((value * 1e7).round() / 1e7) as f32
}

// Linear light, so a blend of two hues doesn't darken between them.
fn linear_color(index: usize) -> [f32; 3] {
    let [_, red, green, blue] = GENUS_PALETTE[index.min(GENUS_PALETTE.len() - 1)].to_be_bytes();
    [red, green, blue].map(|byte| libm::pow(f64::from(byte) / 255.0, 2.2) as f32)
}

// For each output pixel along one axis, the two texels the GPU's bilinear filter reads and the
// second's weight, with the texture clamped to its edge.
fn texel_pairs(
    output: usize,
    offset: f32,
    scale: f32,
    margin: f32,
    size: usize,
) -> Vec<(usize, usize, f32)> {
    let last = size as i64 - 1;
    (0..output)
        .map(|index| {
            let at = margin + (index as f32 + 0.5) / scale + offset - 0.5;
            let low = at.floor();
            let first = (low as i64).clamp(0, last) as usize;
            let second = (low as i64 + 1).clamp(0, last) as usize;
            (first, second, at - low)
        })
        .collect()
}

// Slots are interleaved, padded to whole groups of this many, so each step works on a group.
const LANES: usize = 4;

// x^(1/2.2) is read off a table of this many steps, within 1e-4 of the power for any mix of the
// palette, whose darkest channel is 0.011 in linear light.
const GAMMA_STEPS: usize = 4096;

// The patch with every slot of a pixel side by side, `stride` values a pixel.
struct Patch {
    values: Vec<f32>,
    size: usize,
    stride: usize,
}

fn lerp_groups(out: &mut [f32], low: &[f32], high: &[f32], blend: f32) {
    let groups = out.as_chunks_mut::<LANES>().0.iter_mut().zip(
        low.as_chunks::<LANES>()
            .0
            .iter()
            .zip(high.as_chunks::<LANES>().0),
    );
    for (out, (low, high)) in groups {
        *out = std::array::from_fn(|lane| low[lane] + (high[lane] - low[lane]) * blend);
    }
}

// One read of the patch at a fixed offset, every slot at once: two source rows filtered across
// and kept, so each is filtered once.
struct Read {
    columns: Vec<(usize, usize, f32)>,
    rows: Vec<(usize, usize, f32)>,
    weight: f32,
    kept: [Option<usize>; 2],
    lines: [Vec<f32>; 2],
}

impl Read {
    fn new(offset: [f32; 2], weight: f32, grid: &Grid, patch: &Patch) -> Self {
        let pairs = |offset| texel_pairs(grid.output, offset, grid.scale, grid.margin, patch.size);
        Self {
            columns: pairs(offset[0]),
            rows: pairs(offset[1]),
            weight,
            kept: [None; 2],
            lines: [
                vec![0.0; grid.output * patch.stride],
                vec![0.0; grid.output * patch.stride],
            ],
        }
    }

    // The source row `row` filtered across into kept line `which`.
    fn fill(&mut self, which: usize, patch: &Patch, row: usize) {
        if self.kept[which] == Some(row) {
            return;
        }
        let stride = patch.stride;
        let source = &patch.values[row * patch.size * stride..(row + 1) * patch.size * stride];
        for (out, &(first, second, blend)) in self.lines[which]
            .chunks_exact_mut(stride)
            .zip(&self.columns)
        {
            let low = &source[first * stride..(first + 1) * stride];
            let high = &source[second * stride..(second + 1) * stride];
            lerp_groups(out, low, high, blend);
        }
        self.kept[which] = Some(row);
    }

    // Adds this read's squared sample of every slot along output row `row` into `sums`.
    fn add(&mut self, patch: &Patch, row: usize, sums: &mut [f32]) {
        let (first, second, blend) = self.rows[row];
        // A kept line moved to the other side is reused rather than filtered again.
        if self.kept[1] == Some(first) && self.kept[0] != Some(first) {
            self.lines.swap(0, 1);
            self.kept.swap(0, 1);
        }
        self.fill(0, patch, first);
        self.fill(1, patch, second);
        let [low, high] = &self.lines;
        let weight = self.weight;
        for ((sum, &low), &high) in sums.iter_mut().zip(low).zip(high) {
            let root = low + (high - low) * blend;
            *sum += weight * root * root;
        }
    }
}

// Where the output pixels fall on the patch.
struct Grid {
    output: usize,
    scale: f32,
    margin: f32,
}

/// Draws one pollen tile: `sources[layer]` are the decoded tiles of that packed layer in
/// `cut.sources()` order (empty for a layer not read), `cut` from [`pollen_cut`].
///
/// Returns `256 * ratio` square straight RGBA, or None where nothing is in flower or no source
/// tile holds anything.
pub fn draw_pollen(
    cut: &Cut,
    tile: TileId,
    sources: &[Vec<Option<&[u8]>>],
    look: &PollenLook,
    theme: Theme,
    ratio: u32,
) -> Option<Vec<u8>> {
    let present: Vec<bool> = (0..POLLEN_LAYERS)
        .map(|layer| {
            sources
                .get(layer)
                .is_some_and(|tiles| tiles.iter().any(Option::is_some))
        })
        .collect();
    if look.layers().is_empty() || !present.iter().any(|&found| found) {
        return None;
    }
    // The slots drawn, each with its level and its patch on 0..1 as the texture reads it.
    let mut slots = Vec::new();
    let mut planes = Vec::new();
    for slot in 0..SLOTS {
        let level = look.levels[slot] as f32;
        let layer = slot / SLOTS_PER_LAYER;
        if level <= 0.0 || !present[layer] {
            continue;
        }
        let channel = [Channel::Red, Channel::Green, Channel::Blue][slot % SLOTS_PER_LAYER];
        planes.push(cut.assemble(&sources[layer], channel));
        slots.push((slot, level * full_scale(slot) as f32));
    }
    if slots.is_empty() {
        return None;
    }
    let size = cut.size();
    let stride = slots.len().div_ceil(LANES) * LANES;
    let mut values = vec![0_f32; size * size * stride];
    for (index, plane) in planes.iter().enumerate() {
        for (pixel, &byte) in plane.iter().enumerate() {
            values[pixel * stride + index] = byte / 255.0;
        }
    }
    let patch = Patch {
        values,
        size,
        stride,
    };
    let grid = Grid {
        output: TILE_SIZE * ratio as usize,
        scale: (cut.scale() * ratio) as f32,
        margin: cut.margin() as f32,
    };

    let tail = match look.wind {
        Some(wind) if cut.margin() > 0 => tail_weight(wind.speed) as f32,
        _ => 0.0,
    };
    let mut center = Read::new([0.0, 0.0], 1.0, &grid, &patch);
    let mut taps = Vec::new();
    let mut carried = 0.0;
    if tail > 0.0 {
        let Tail {
            weights,
            carried: share,
        } = Tail::new();
        carried = glsl(share);
        let pixels_per_meter = source_pixels_per_meter(tile);
        let bearing = look.wind.map_or(0.0, |wind| wind.from_deg).to_radians();
        let upwind = [
            (libm::sin(bearing) * pixels_per_meter) as f32,
            (-libm::cos(bearing) * pixels_per_meter) as f32,
        ];
        let fan = FAN_DEGREES.to_radians();
        let (cos, sin) = (glsl(libm::cos(fan)), glsl(libm::sin(fan)));
        let left = [
            cos * upwind[0] - sin * upwind[1],
            sin * upwind[0] + cos * upwind[1],
        ];
        let right = [
            cos * upwind[0] + sin * upwind[1],
            -sin * upwind[0] + cos * upwind[1],
        ];
        for (tap, &meters) in TAP_METERS.iter().enumerate() {
            let weight = glsl(weights[tap]) / 3.0;
            for direction in [upwind, left, right] {
                let offset = direction.map(|component| component * meters as f32);
                taps.push(Read::new(offset, weight, &grid, &patch));
            }
        }
    }

    let (max_alpha, pale, deep) = match theme {
        Theme::Light => (LIGHT_ALPHA, 1.0, DEEP_LIGHT),
        Theme::Dark => (DARK_ALPHA, 0.12, DEEP_DARK),
    };
    let palette: Vec<[f32; 3]> = slots
        .iter()
        .map(|&(slot, _)| linear_color(look.colors[slot]))
        .collect();
    let gamma: Vec<f32> = (0..=GAMMA_STEPS)
        .map(|step| (step as f32 / GAMMA_STEPS as f32).powf(1.0 / 2.2))
        .collect();
    let encode = |linear: f32| -> f32 {
        let at = linear.clamp(0.0, 1.0) * GAMMA_STEPS as f32;
        let step = (at as usize).min(GAMMA_STEPS - 1);
        gamma[step] + (gamma[step + 1] - gamma[step]) * (at - step as f32)
    };
    let keep = 1.0 - carried * tail;
    let output = grid.output;
    let mut core = vec![0_f32; output * stride];
    let mut gathered = vec![0_f32; output * stride];
    // Along one output row, slot by slot, so each step runs down the row.
    let mut levels = vec![vec![0_f32; output]; slots.len()];
    let mut totals = vec![0_f32; output];
    let mut mixed = [
        vec![0_f32; output],
        vec![0_f32; output],
        vec![0_f32; output],
    ];
    let mut weights = vec![0_f32; output];
    let mut pixels = vec![0_u8; output * output * 4];
    for (row, line) in pixels.chunks_exact_mut(output * 4).enumerate() {
        core.fill(0.0);
        center.add(&patch, row, &mut core);
        gathered.fill(0.0);
        for read in &mut taps {
            read.add(&patch, row, &mut gathered);
        }
        totals.fill(0.0);
        for (index, ((_, level), along)) in slots.iter().zip(&mut levels).enumerate() {
            let values = core[index..]
                .iter()
                .step_by(stride)
                .zip(gathered[index..].iter().step_by(stride));
            for ((out, total), (core, gathered)) in along.iter_mut().zip(&mut totals).zip(values) {
                *out = (core * keep + gathered * tail) * level;
                *total += *out;
            }
        }
        for total in &mut totals {
            // The reciprocal from here on; nothing drawn is left at 0.
            *total = if *total > 0.0 { 1.0 / *total } else { 0.0 };
        }
        for sums in mixed.iter_mut().chain([&mut weights]) {
            sums.fill(0.0);
        }
        for (along, color) in levels.iter().zip(&palette) {
            // The fourth power of the share, so a street takes its leading source's clean hue.
            let [red, green, blue] = &mut mixed;
            let sums = red.iter_mut().zip(green.iter_mut()).zip(blue.iter_mut());
            for ((((red, green), blue), weight), (&level, &per_total)) in
                sums.zip(&mut weights).zip(along.iter().zip(&totals))
            {
                let share = level * per_total;
                let squared = share * share;
                let fourth = squared * squared;
                *red += color[0] * fourth;
                *green += color[1] * fourth;
                *blue += color[2] * fourth;
                *weight += fourth;
            }
        }
        for (column, out) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let per_total = totals[column];
            if per_total == 0.0 {
                continue;
            }
            let strength = (1.0 / (per_total * DISPLAY_FULL as f32)).min(1.0).sqrt();
            let per_weight = 1.0 / weights[column];
            for (byte, sums) in out.iter_mut().zip(&mixed) {
                let hue = encode(sums[column] * per_weight);
                let sparse = hue + (pale - hue) * PALE;
                let dense = hue * deep;
                let shaded = (sparse + (dense - sparse) * strength).clamp(0.0, 1.0);
                *byte = (shaded * 255.0).round() as u8;
            }
            out[3] = (max_alpha * strength * 255.0).round() as u8;
        }
    }
    Some(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tail_margin_grows_with_zoom_and_stops_at_its_cap() {
        let at = |z: u32, x: u32, y: u32| pollen_cut(TileId { z, x, y }).margin();
        assert_eq!(at(11, 603, 769), 0);
        assert_eq!(at(12, 1206, 1539), 11);
        assert_eq!(at(13, 2412, 3078), 21);
        assert_eq!(at(14, 4824, 6158), 42);
        // Magnified tiles read the z14 field, so they take its margin.
        assert_eq!(at(16, 19_296, 24_632), 42);
        // Far north a meter is more pixels, and the margin stops at its cap.
        assert_eq!(at(14, 8000, 2000), MAX_MARGIN as usize);
    }

    #[test]
    fn only_layers_in_flower_are_read() {
        let mut levels = [0.0; SLOTS];
        levels[4] = 0.5;
        levels[11] = 0.1;
        let look = PollenLook {
            levels,
            colors: [UNNAMED_COLOR; SLOTS],
            wind: None,
        };
        assert_eq!(look.layers(), [1, 3]);
    }
}
