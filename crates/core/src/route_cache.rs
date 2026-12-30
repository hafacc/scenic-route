//! The route answer as one slider moves: the optimal path is piecewise-constant in one weight, so
//! samples sharing a path bracket it; a port of web/src/routing/route-cache.ts.

use crate::cost::{Factor, Weights};
use crate::js::{js_round, to_fixed};
use crate::search::RouteResult;
use crate::snap::Snap;

// Quantized so slider values equal in intent match despite float drift.
const WEIGHT_SCALE: f64 = 1000.0;

fn quantize_weights(weights: &Weights) -> Weights {
    let mut quantized = *weights;
    for factor in Factor::BY_KEY {
        quantized.set(
            factor,
            js_round(weights.get(factor) * WEIGHT_SCALE) / WEIGHT_SCALE,
        );
    }
    quantized
}

fn same_weights(left: &Weights, right: &Weights) -> bool {
    left.switches() == right.switches()
        && Factor::BY_KEY
            .into_iter()
            .all(|factor| left.get(factor) == right.get(factor))
}

/// A route's directed steps, or None for no route: what tells one path from another.
type Signature = Option<Vec<(usize, bool)>>;

fn path_signature(result: Option<&RouteResult>) -> Signature {
    result.map(|result| {
        result
            .steps
            .iter()
            .map(|step| (step.edge, step.forward))
            .collect()
    })
}

#[derive(Clone)]
struct Sample {
    // The active axis's weight.
    value: f64,
    signature: Signature,
    result: Option<RouteResult>,
}

/// The route the cache answered with, and whether its path differs from the previous answer's.
#[derive(Clone, Debug, PartialEq)]
pub struct CachedRoute {
    /// The route, or None when no route is finite.
    pub result: Option<RouteResult>,
    /// Whether the path changed since the last answer.
    pub changed: bool,
}

/// Brackets one slider at a time; clears when the endpoints change.
#[derive(Default)]
pub(crate) struct RouteCache {
    endpoints_key: String,
    // The slider the samples bracket; None when none is established.
    axis: Option<Factor>,
    // Ascending by the active axis's weight, all at one fixed context.
    samples: Vec<Sample>,
    // The previous call's quantized weights.
    last: Option<Weights>,
    last_result: Option<RouteResult>,
    last_signature: Option<Signature>,
}

impl RouteCache {
    /// The route for these weights, from the samples where they bracket it, else from `search`.
    pub(crate) fn route(
        &mut self,
        start: &Snap,
        dest: &Snap,
        weights: &Weights,
        mut search: impl FnMut(&Weights) -> Option<RouteResult>,
    ) -> CachedRoute {
        let current = quantize_weights(weights);
        let endpoints_key = format!(
            "{}:{}|{}:{}",
            start.edge,
            to_fixed(start.meters_from_a, 2),
            dest.edge,
            to_fixed(dest.meters_from_a, 2)
        );
        if endpoints_key != self.endpoints_key {
            self.endpoints_key = endpoints_key;
            self.axis = None;
            self.samples.clear();
            self.last = None;
            self.last_signature = None;
        }

        if let Some(last) = &self.last
            && same_weights(&current, last)
        {
            return CachedRoute {
                result: self.last_result.clone(),
                changed: false,
            };
        }

        // A first call, a toggled gate, or two weights moving at once has no single bracketable axis.
        let mut active = None;
        if let Some(last) = &self.last
            && current.switches() == last.switches()
        {
            let moved: Vec<Factor> = Factor::BY_KEY
                .into_iter()
                .filter(|&factor| current.get(factor) != last.get(factor))
                .collect();
            if moved.len() == 1 {
                active = Some(moved[0]);
            }
        }

        match active {
            None => {
                self.axis = None;
                self.samples.clear();
            }
            Some(active) if self.axis != Some(active) => {
                // The just-computed point is still valid, since only the active slider moved.
                self.axis = Some(active);
                self.samples = match (&self.last, &self.last_signature) {
                    (Some(last), Some(signature)) => vec![Sample {
                        value: last.get(active),
                        signature: signature.clone(),
                        result: self.last_result.clone(),
                    }],
                    _ => Vec::new(),
                };
            }
            Some(_) => {}
        }

        let sample = match self.axis {
            None => {
                let result = search(&current);
                Sample {
                    value: current.tree,
                    signature: path_signature(result.as_ref()),
                    result,
                }
            }
            Some(axis) => self.sample_for(&current, axis, search),
        };

        let changed = self.last_signature.as_ref() != Some(&sample.signature);
        self.last = Some(current);
        self.last_result = sample.result.clone();
        self.last_signature = Some(sample.signature.clone());
        CachedRoute {
            result: sample.result,
            changed,
        }
    }

    // Only the active axis varies across samples, so an interval bracketed by one path stays that path.
    fn sample_for(
        &mut self,
        weights: &Weights,
        axis: Factor,
        mut search: impl FnMut(&Weights) -> Option<RouteResult>,
    ) -> Sample {
        let axis_value = weights.get(axis);
        let mut below: Option<usize> = None;
        let mut above: Option<usize> = None;
        let mut insert_at = self.samples.len();
        for (index, sample) in self.samples.iter().enumerate() {
            if sample.value == axis_value {
                return sample.clone();
            } else if sample.value < axis_value {
                below = Some(index);
            } else {
                above = Some(index);
                insert_at = index;
                break; // ascending, so the first sample above the value is the nearest one
            }
        }
        if let (Some(below), Some(above)) = (below, above)
            && self.samples[below].signature == self.samples[above].signature
        {
            return self.samples[below].clone(); // the same path is optimal across the whole interval
        }
        let result = search(weights);
        let sample = Sample {
            value: axis_value,
            signature: path_signature(result.as_ref()),
            result,
        };
        self.samples.insert(insert_at, sample.clone());
        sample
    }
}
