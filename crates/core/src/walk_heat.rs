//! The walks layer: a glow along the streets walked, drawn at every zoom. Ports of
//! web/src/walks/heat.ts and heat-raster.ts, with the layer's one color (`WALK_COLOR` in
//! web/src/overlays/colors.ts) as the ramp the web's tile worker draws it through.

use crate::familiar::FamiliarField;
use crate::graph::Graph;
use crate::js::js_round;
use crate::mvt::{project_x, project_y};
use crate::walk_joins::join_walks;
use crate::wash::{Channel, Ramp, Theme};

/// A heat tile's side in pixels.
pub const HEAT_TILE_SIZE: usize = 256;
// About a block's width at z13 and further out.
const HEAT_RADIUS_PX: f64 = 3.0;
const HEAT_RADIUS_ZOOM: u32 = 13;
// Closer in the glow narrows toward the sidewalk it follows: 20 m across at z16, 7 m at z19.
const HEAT_RADIUS_PER_ZOOM: f64 = 1.4;
// One street walked today lands at five sixths.
const HEAT_GAIN: f64 = 1.8;

/// One straight piece of a street walked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeatLine {
    /// Its first end in zoom-0 world pixels.
    pub from: [f64; 2],
    /// Its other end.
    pub to: [f64; 2],
    /// How familiar the street is, in (0, 1].
    pub familiarity: f64,
}

/// Every straight piece of the streets walked, joined over intersections by [`join_walks`].
pub fn heat_lines(graph: &Graph, field: &FamiliarField) -> Vec<HeatLine> {
    let walked: Vec<u8> = (0..graph.edge_count())
        .map(|edge| field.byte(edge))
        .collect();
    let mut lines = Vec::new();
    for (edge, &strength) in join_walks(graph, &walked).iter().enumerate() {
        if strength == 0 {
            continue;
        }
        let (lngs, lats) = graph.edge_path(edge);
        let spots: Vec<[f64; 2]> = lngs
            .iter()
            .zip(&lats)
            .map(|(&lng, &lat)| [project_x(lng, 0), project_y(lat, 0)])
            .collect();
        lines.extend(spots.windows(2).map(|ends| HeatLine {
            from: ends[0],
            to: ends[1],
            familiarity: f64::from(strength) / 255.0,
        }));
    }
    lines
}

/// How far from a street its glow reaches, in pixels of a tile at level `z`.
pub fn heat_radius(z: u32) -> f64 {
    HEAT_RADIUS_PX
        * libm::pow(
            HEAT_RADIUS_PER_ZOOM,
            f64::from(z.saturating_sub(HEAT_RADIUS_ZOOM)),
        )
}

// The integral from 0 to `along` of a cone of `radius`, on a line `away` from its center.
fn cone_to(along: f64, away: f64, radius: f64) -> f64 {
    let slant = (away * away + along * along).sqrt();
    let flat = along.abs();
    let curved = away * away * libm::log((flat + slant) / away);
    let area = flat - (flat * slant + curved) / (2.0 * radius);
    if along < 0.0 { -area } else { area }
}

/// One heat tile's alpha, a byte per pixel: each line's integral under a cone around the pixel,
/// summed, so lines meeting end to end read as one; a sum past what the strongest of them gives
/// alone is cut to it, so a corner or a crossing is no darker than its streets.
pub fn heat_alpha(lines: &[HeatLine], z: u32, x: u32, y: u32) -> Vec<u8> {
    let size = HEAT_TILE_SIZE;
    let scale = 2_f64.powi(z as i32);
    let radius = heat_radius(z);
    let edge = size as f64;
    let place = |[world_x, world_y]: [f64; 2]| {
        (
            world_x * scale - f64::from(x) * edge,
            world_y * scale - f64::from(y) * edge,
        )
    };
    // Single precision, as the web's Float32Array sums them.
    let mut sums = vec![0_f32; size * size];
    let mut tops = vec![0_f32; size * size];
    for line in lines {
        let ((x0, y0), (x1, y1)) = (place(line.from), place(line.to));
        let length = ((x1 - x0) * (x1 - x0) + (y1 - y0) * (y1 - y0)).sqrt();
        let from_x = (x0.min(x1) - radius).floor().max(0.0);
        let to_x = (x0.max(x1) + radius).ceil().min(edge - 1.0);
        let from_y = (y0.min(y1) - radius).floor().max(0.0);
        let to_y = (y0.max(y1) + radius).ceil().min(edge - 1.0);
        if length == 0.0 || from_x > to_x || from_y > to_y {
            continue;
        }
        let (unit_x, unit_y) = ((x1 - x0) / length, (y1 - y0) / length);
        for row in from_y as usize..=to_y as usize {
            for column in from_x as usize..=to_x as usize {
                let right = column as f64 + 0.5 - x0;
                let down = row as f64 + 0.5 - y0;
                // Never quite on the line, where the integral's logarithm has no value.
                let away = (right * unit_y - down * unit_x).abs().max(1e-6);
                if away >= radius {
                    continue;
                }
                let along = right * unit_x + down * unit_y;
                let reach = (radius * radius - away * away).sqrt();
                let from = (-along).max(-reach);
                let to = (length - along).min(reach);
                if from < to {
                    let pixel = row * size + column;
                    let share = cone_to(to, away, radius) - cone_to(from, away, radius);
                    sums[pixel] = (f64::from(sums[pixel]) + line.familiarity * share) as f32;
                    tops[pixel] = tops[pixel].max(line.familiarity as f32);
                }
            }
        }
    }
    sums.into_iter()
        .zip(tops)
        .map(|(sum, top)| {
            let share = (f64::from(sum) / radius).min(f64::from(top));
            js_round(255.0 * (1.0 - libm::exp(-HEAT_GAIN * share))) as u8
        })
        .collect()
}

/// The heat layer's color as RGB: indigo, a step lighter in the dark so a faint street reads.
pub fn walk_color(theme: Theme) -> [u8; 3] {
    match theme {
        Theme::Light => [0x4f, 0x46, 0xe5],
        Theme::Dark => [0x81, 0x8c, 0xf8],
    }
}

/// The glow's ramp: the layer's one color, its alpha the tile's.
pub fn walk_ramp(theme: Theme) -> Ramp {
    Ramp {
        stops: vec![walk_color(theme)],
        value: Channel::Alpha,
        value_full: 1.0,
        alpha: Channel::Alpha,
        alpha_full: 1.0,
        alpha_curve: 1.0,
        max_alpha: 1.0,
        relief: None,
        relief_scale: 1.0,
    }
}
