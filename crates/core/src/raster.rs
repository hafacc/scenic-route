//! Shapes filled as Chrome's GPU canvas fills them: four samples a pixel, averaged.
//!
//! The web's tile worker strokes sidewalks and commercial bands on an `OffscreenCanvas`, which
//! Chrome rasterizes on the GPU with 4x multisampling rather than with coverage antialiasing; so
//! each shape here is filled without antialiasing once per sample position and the four averaged.

use tiny_skia::{Color, FillRule, Paint, Path, Pixmap, Stroke, Transform};

// The standard 4x sample positions within a pixel, from its top-left corner.
const SAMPLES: [(f32, f32); 4] = [
    (0.375, 0.125),
    (0.875, 0.375),
    (0.125, 0.625),
    (0.625, 0.875),
];

/// A path's stroke outline at `resolution` device pixels per unit, to fill with [`fill_shapes`].
pub(crate) fn outline(path: &Path, stroke: &Stroke, resolution: f32) -> Option<Path> {
    path.stroke(stroke, resolution)
}

/// Fills each outline in its straight RGBA color in order, each over the ones before, into a
/// `side` square, `transform` taking path units to pixels. Returns premultiplied RGBA.
pub(crate) fn fill_shapes(
    side: u32,
    shapes: &[(Path, [u8; 4])],
    transform: Transform,
) -> Option<Vec<u8>> {
    let mut sums = vec![0_u32; side as usize * side as usize * 4];
    for (sample_x, sample_y) in SAMPLES {
        let mut pixmap = Pixmap::new(side, side)?;
        // A pixel is filled where its center is covered, so move the sample onto the center.
        let shifted = transform.post_translate(0.5 - sample_x, 0.5 - sample_y);
        for (path, [red, green, blue, alpha]) in shapes {
            let mut paint = Paint {
                anti_alias: false,
                ..Paint::default()
            };
            paint.set_color(Color::from_rgba8(*red, *green, *blue, *alpha));
            pixmap.fill_path(path, &paint, FillRule::Winding, shifted, None);
        }
        for (sum, &byte) in sums.iter_mut().zip(pixmap.data()) {
            *sum += u32::from(byte);
        }
    }
    let count = SAMPLES.len() as u32;
    Some(
        sums.into_iter()
            .map(|sum| ((sum + count / 2) / count) as u8)
            .collect(),
    )
}
