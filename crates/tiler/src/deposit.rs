//! Crowns splatted into a tile's pixel plane, and the bucketed tree index the splats query.

// The meter-space bucket edge the tree index sorts into, so a box query scans one run per row.
const BUCKET_METERS: f64 = 60.0;

/// Adds `amount` at a fractional pixel position, split over its four nearest pixel centers.
pub(crate) fn deposit_point(
    plane: &mut [f32],
    width: usize,
    pixel_x: f64,
    pixel_y: f64,
    amount: f64,
) {
    let (fx, fy) = (pixel_x - 0.5, pixel_y - 0.5);
    let (x0, y0) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - x0, fy - y0);
    for (dx, dy, weight) in [
        (0, 0, (1.0 - tx) * (1.0 - ty)),
        (1, 0, tx * (1.0 - ty)),
        (0, 1, (1.0 - tx) * ty),
        (1, 1, tx * ty),
    ] {
        let (px, py) = (x0 as i64 + dx, y0 as i64 + dy);
        if px >= 0 && py >= 0 && (px as usize) < width && (py as usize) < width {
            plane[py as usize * width + px as usize] += (amount * weight) as f32;
        }
    }
}

/// Adds an antialiased disc's per-pixel coverage, each pixel's times `weight`.
pub(crate) fn deposit_disc(
    plane: &mut [f32],
    width: usize,
    center_x: f64,
    center_y: f64,
    radius: f64,
    weight: f64,
) {
    let x0 = (center_x - radius - 1.0).floor().max(0.0) as usize;
    let x1 = (center_x + radius + 1.0).ceil().clamp(0.0, width as f64) as usize;
    let y0 = (center_y - radius - 1.0).floor().max(0.0) as usize;
    let y1 = (center_y + radius + 1.0).ceil().clamp(0.0, width as f64) as usize;
    for iy in y0..y1 {
        let dy = iy as f64 + 0.5 - center_y;
        for ix in x0..x1 {
            let dx = ix as f64 + 0.5 - center_x;
            let coverage = (radius + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0);
            if coverage > 0.0 {
                plane[iy * width + ix] += (coverage * weight) as f32;
            }
        }
    }
}

/// Trees in a CSR meter-space index, each with a payload; a row's buckets are one run.
pub(crate) struct TreeIndex<P> {
    xs: Vec<f64>,
    ys: Vec<f64>,
    crown_radii_m: Vec<f64>, // in bucket order alongside xs/ys
    payloads: Vec<P>,        // in the same bucket order
    starts: Vec<u32>,
    cols: usize,
    rows: usize,
    min_x: f64,
    min_y: f64,
    max_crown_m: f64, // the largest crown, so a query knows how far a crown can reach past the box
}

impl<P: Copy + Default> TreeIndex<P> {
    /// Indexes trees given as parallel meter-space columns.
    pub(crate) fn new(tree_x: &[f64], tree_y: &[f64], crowns_m: &[f64], payloads: &[P]) -> Self {
        let count = tree_x.len();
        let max_crown_m = crowns_m.iter().copied().fold(0.0, f64::max);
        let min_x = tree_x.iter().copied().fold(f64::INFINITY, f64::min);
        let min_y = tree_y.iter().copied().fold(f64::INFINITY, f64::min);
        let max_x = tree_x.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let max_y = tree_y.iter().copied().fold(f64::NEG_INFINITY, f64::max);

        let cols = (((max_x - min_x) / BUCKET_METERS).floor() as usize + 1).max(1);
        let rows = (((max_y - min_y) / BUCKET_METERS).floor() as usize + 1).max(1);
        let mut starts = vec![0u32; cols * rows + 1];
        let buckets: Vec<usize> = (0..count)
            .map(|tree| {
                let col = ((tree_x[tree] - min_x) / BUCKET_METERS).floor() as usize;
                let row = ((tree_y[tree] - min_y) / BUCKET_METERS).floor() as usize;
                row * cols + col
            })
            .collect();
        for bucket in &buckets {
            starts[bucket + 1] += 1;
        }
        for bucket in 0..cols * rows {
            starts[bucket + 1] += starts[bucket];
        }

        let mut xs = vec![0.0; count];
        let mut ys = vec![0.0; count];
        let mut crown_radii_m = vec![0.0; count];
        let mut sorted = vec![P::default(); count];
        let mut cursors = starts.clone();
        for (tree, bucket) in buckets.iter().enumerate() {
            let slot = cursors[*bucket] as usize;
            cursors[*bucket] += 1;
            xs[slot] = tree_x[tree];
            ys[slot] = tree_y[tree];
            crown_radii_m[slot] = crowns_m[tree];
            sorted[slot] = payloads[tree];
        }
        Self {
            xs,
            ys,
            crown_radii_m,
            payloads: sorted,
            starts,
            cols,
            rows,
            min_x,
            min_y,
            max_crown_m,
        }
    }

    /// The largest crown radius, in meters.
    pub(crate) fn max_crown_m(&self) -> f64 {
        self.max_crown_m
    }

    /// Every tree within `reach` of the box, as (x, y, crown_radius_m, payload).
    pub(crate) fn for_each_in_box(
        &self,
        min_x: f64,
        min_y: f64,
        max_x: f64,
        max_y: f64,
        reach: f64,
        mut visit: impl FnMut(f64, f64, f64, P),
    ) {
        if self.xs.is_empty() {
            return;
        }
        let Some((low_col, high_col, low_row, high_row)) =
            self.span(min_x, min_y, max_x, max_y, reach)
        else {
            return;
        };
        let (low_x, high_x, low_y, high_y) =
            (min_x - reach, max_x + reach, min_y - reach, max_y + reach);
        for row in low_row..=high_row {
            let base = row * self.cols;
            let from = self.starts[base + low_col] as usize;
            let to = self.starts[base + high_col + 1] as usize;
            for tree in from..to {
                let tree_x = self.xs[tree];
                let tree_y = self.ys[tree];
                if tree_x >= low_x && tree_x <= high_x && tree_y >= low_y && tree_y <= high_y {
                    visit(
                        tree_x,
                        tree_y,
                        self.crown_radii_m[tree],
                        self.payloads[tree],
                    );
                }
            }
        }
    }

    // The buckets a box grown by `radius` reaches, or None when it reaches none of them.
    fn span(
        &self,
        min_x: f64,
        min_y: f64,
        max_x: f64,
        max_y: f64,
        radius: f64,
    ) -> Option<(usize, usize, usize, usize)> {
        let low_col = ((min_x - radius - self.min_x) / BUCKET_METERS)
            .floor()
            .max(0.0);
        let high_col = ((max_x + radius - self.min_x) / BUCKET_METERS)
            .floor()
            .min((self.cols - 1) as f64);
        let low_row = ((min_y - radius - self.min_y) / BUCKET_METERS)
            .floor()
            .max(0.0);
        let high_row = ((max_y + radius - self.min_y) / BUCKET_METERS)
            .floor()
            .min((self.rows - 1) as f64);
        if low_col > high_col || low_row > high_row {
            None
        } else {
            Some((
                low_col as usize,
                high_col as usize,
                low_row as usize,
                high_row as usize,
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{TreeIndex, deposit_disc, deposit_point};

    #[test]
    fn a_crown_deposits_its_area_whether_a_point_or_a_disc() {
        let width = 32;
        let mut point = vec![0f32; width * width];
        deposit_point(&mut point, width, 10.3, 12.8, 0.5);
        assert!((point.iter().sum::<f32>() - 0.5).abs() < 1e-5);

        let mut disc = vec![0f32; width * width];
        deposit_disc(&mut disc, width, 16.0, 16.0, 5.0, 1.0);
        let area = std::f32::consts::PI * 25.0;
        assert!((disc.iter().sum::<f32>() - area).abs() / area < 0.02);
    }

    #[test]
    fn a_box_query_finds_only_the_trees_it_reaches() {
        let index = TreeIndex::new(&[0.0, 500.0], &[0.0, 500.0], &[2.0, 2.0], &[7u8, 9u8]);
        let mut found = Vec::new();
        index.for_each_in_box(-10.0, -10.0, 10.0, 10.0, 2.0, |_, _, _, payload| {
            found.push(payload)
        });
        assert_eq!(found, vec![7]);
    }
}
