//! Walking speed on hills; a port of web/src/routing/walk-speed.ts.

use crate::graph::Graph;

/// NYC DCP Pedestrian Level of Service Study (2006): Lower Manhattan pedestrians averaged 1.30 m/s.
pub const WALK_METERS_PER_SECOND: f64 = 1.3;

// Mirrors REFERENCE_GRADE in crates/tiler/src/relief.rs.
const RELIEF_MAX_GRADE: f64 = 0.35;
const TOBLER_FALLOFF: f64 = 3.5;
// The descent Tobler walks fastest on.
const TOBLER_PEAK_GRADE: f64 = 0.05;
const DOWNHILL_GRADE_CEILING: f64 = 2.0 * TOBLER_PEAK_GRADE;

/// Grade climbed walking a to b, as a fraction.
pub fn ascent_grade(graph: &Graph, edge: usize) -> f64 {
    (f64::from(graph.ascent(edge)) / 255.0) * RELIEF_MAX_GRADE
}

/// Grade dropped walking a to b, as a fraction.
pub fn descent_grade(graph: &Graph, edge: usize) -> f64 {
    (f64::from(graph.descent(edge)) / 255.0) * RELIEF_MAX_GRADE
}

/// Climb plus drop, so direction-free.
pub fn edge_grade(graph: &Graph, edge: usize) -> f64 {
    ascent_grade(graph, edge) + descent_grade(graph, edge)
}

/// Tobler's hiking function, signed and normalized to 1 on the flat.
pub fn grade_speed_factor(grade: f64) -> f64 {
    libm::exp(-TOBLER_FALLOFF * ((grade + TOBLER_PEAK_GRADE).abs() - TOBLER_PEAK_GRADE))
}

// Reads the edge as one climb then one drop at the same |grade|.
fn speed_factor(ascent: f64, descent: f64) -> f64 {
    let grade = ascent + descent;
    if grade == 0.0 {
        1.0
    } else {
        grade / (ascent / grade_speed_factor(grade) + descent / grade_speed_factor(-grade))
    }
}

/// Every edge's walking seconds both ways, baked once since the relax loop reads them constantly.
#[derive(Default)]
pub(crate) struct WalkSeconds {
    forward: Vec<f64>,
    backward: Vec<f64>,
    pub max_speed_factor: f64,
}

impl WalkSeconds {
    pub fn bake(graph: &Graph) -> Self {
        let edge_count = graph.edge_count();
        let mut forward = Vec::with_capacity(edge_count);
        let mut backward = Vec::with_capacity(edge_count);
        let mut best: f64 = 1.0;
        for edge in 0..edge_count {
            let ascent = ascent_grade(graph, edge);
            let descent = descent_grade(graph, edge);
            let length = graph.length(edge);
            forward.push(length / (WALK_METERS_PER_SECOND * speed_factor(ascent, descent)));
            backward.push(length / (WALK_METERS_PER_SECOND * speed_factor(descent, ascent)));
            let grade = edge_grade(graph, edge);
            if grade == 0.0 || grade >= DOWNHILL_GRADE_CEILING {
                continue;
            }
            // The faster direction puts more of the edge on the descent.
            let least = ascent.min(descent);
            best = best.max(speed_factor(least, grade - least));
        }
        Self {
            forward,
            backward,
            max_speed_factor: best,
        }
    }

    #[inline]
    pub fn seconds(&self, edge: usize, forward: bool) -> f64 {
        if forward {
            self.forward[edge]
        } else {
            self.backward[edge]
        }
    }
}

/// Seconds per meter on an edge; route ends are priced off this.
#[inline]
pub fn walk_seconds_per_meter(graph: &Graph, edge: usize, forward: bool) -> f64 {
    let length = graph.length(edge);
    if length == 0.0 {
        0.0
    } else {
        graph.walk_seconds(edge, forward) / length
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_is_one_and_a_gentle_descent_is_fastest() {
        assert_eq!(grade_speed_factor(0.0), 1.0);
        assert!(grade_speed_factor(-0.05) > 1.0);
        assert_eq!(speed_factor(0.0, 0.0), 1.0);
    }
}
