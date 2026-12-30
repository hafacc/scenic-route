//! The subway's smoothing: a port of `splinePath` in `web/src/tiles/spline.ts`.

use crate::lanes::{MIN_GAP_PX, PathSink, kept_vertices};
use crate::overlay_json::js_hypot;

// Keeps a repeated vertex from dividing by zero.
const MIN_KNOT: f64 = 1e-6;
// Sharper turns are corners: shapes follow boats backing out of slips, which would fit as loops.
const MAX_SMOOTH_DEGREES: f64 = 90.0;

// Centripetal Catmull-Rom (Yuksel et al. 2011): knots at the square root of each chord, which
// unlike uniform can't loop on uneven spacing.
fn knot(from_x: f64, from_y: f64, to_x: f64, to_y: f64) -> f64 {
    js_hypot(to_x - from_x, to_y - from_y).sqrt().max(MIN_KNOT)
}

// Fritsch–Carlson (1980): monotone per axis keeps each span inside its endpoints' box.
fn monotone(secant: f64, start_tangent: f64, end_tangent: f64) -> (f64, f64) {
    if secant == 0.0 {
        (0.0, 0.0)
    } else {
        let start = (start_tangent / secant).max(0.0);
        let end = (end_tangent / secant).max(0.0);
        let reach = js_hypot(start, end);
        let shrink = if reach > 3.0 { 3.0 / reach } else { 1.0 };
        (start * shrink * secant, end * shrink * secant)
    }
}

// Ends are reflected through, so a corner between two runs stays a corner.
fn run_path(sink: &mut dyn PathSink, xs: &[f64], ys: &[f64], from: usize, to: usize) {
    for span in from..to {
        let before_x = if span > from {
            xs[span - 1]
        } else {
            2.0 * xs[from] - xs[from + 1]
        };
        let before_y = if span > from {
            ys[span - 1]
        } else {
            2.0 * ys[from] - ys[from + 1]
        };
        let (start_x, start_y) = (xs[span], ys[span]);
        let (end_x, end_y) = (xs[span + 1], ys[span + 1]);
        let after_x = if span + 2 <= to {
            xs[span + 2]
        } else {
            2.0 * end_x - start_x
        };
        let after_y = if span + 2 <= to {
            ys[span + 2]
        } else {
            2.0 * end_y - start_y
        };

        let before_knot = knot(before_x, before_y, start_x, start_y);
        let span_knot = knot(start_x, start_y, end_x, end_y);
        let after_knot = knot(end_x, end_y, after_x, after_y);

        // Barry-Goldman tangents, scaled to the span and thirded into Bézier control points.
        let start_tangent_x = ((start_x - before_x) / before_knot
            - (end_x - before_x) / (before_knot + span_knot)
            + (end_x - start_x) / span_knot)
            * span_knot;
        let start_tangent_y = ((start_y - before_y) / before_knot
            - (end_y - before_y) / (before_knot + span_knot)
            + (end_y - start_y) / span_knot)
            * span_knot;
        let end_tangent_x = ((end_x - start_x) / span_knot
            - (after_x - start_x) / (span_knot + after_knot)
            + (after_x - end_x) / after_knot)
            * span_knot;
        let end_tangent_y = ((end_y - start_y) / span_knot
            - (after_y - start_y) / (span_knot + after_knot)
            + (after_y - end_y) / after_knot)
            * span_knot;

        let (limited_start_x, limited_end_x) =
            monotone(end_x - start_x, start_tangent_x, end_tangent_x);
        let (limited_start_y, limited_end_y) =
            monotone(end_y - start_y, start_tangent_y, end_tangent_y);
        sink.bezier_curve_to(
            [
                start_x + limited_start_x / 3.0,
                start_y + limited_start_y / 3.0,
                end_x - limited_end_x / 3.0,
                end_y - limited_end_y / 3.0,
            ],
            end_x,
            end_y,
        );
    }
}

/// The subway's smoothing: a monotone centripetal Catmull-Rom spline, cornered at sharp turns.
pub(crate) fn spline_path(sink: &mut dyn PathSink, xs: &[f64], ys: &[f64]) {
    let (kept_x, kept_y) = kept_vertices(xs, ys, MIN_GAP_PX);
    if kept_x.is_empty() {
        return;
    }
    let min_smooth_cosine = ((MAX_SMOOTH_DEGREES * std::f64::consts::PI) / 180.0).cos();
    sink.move_to(kept_x[0], kept_y[0]);
    let mut from = 0;
    for vertex in 1..kept_x.len().saturating_sub(1) {
        let in_x = kept_x[vertex] - kept_x[vertex - 1];
        let in_y = kept_y[vertex] - kept_y[vertex - 1];
        let out_x = kept_x[vertex + 1] - kept_x[vertex];
        let out_y = kept_y[vertex + 1] - kept_y[vertex];
        let straightness =
            (in_x * out_x + in_y * out_y) / (js_hypot(in_x, in_y) * js_hypot(out_x, out_y));
        if straightness < min_smooth_cosine {
            run_path(sink, &kept_x, &kept_y, from, vertex);
            from = vertex;
        }
    }
    run_path(sink, &kept_x, &kept_y, from, kept_x.len() - 1);
}
