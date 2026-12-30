//! The route cards a plan offers: the lens's best route, the routes a back-off of its weights
//! finds, and the few that differ most; a port of `planRoutes` in web/src/routing/alternatives.ts.
//!
//! The sweep steps `minMultiplier`, not the weight scale, which is a cliff: t = 0 to 0.5 can be one
//! route.

use std::collections::HashMap;
use std::f64::consts::PI;

use crate::cost::{Factor, Weights};
use crate::graph::EdgeKind;
use crate::router::Router;
use crate::search::RouteResult;
use crate::snap::Snap;
use crate::stepwise::pause;

/// Routes nearer than this on average are one route: a street's two pavements stay one card.
pub const DIFFERENT_METERS: f64 = 50.0;

const MAX_CARDS: usize = 4;
/// Factors the back-off never lowers; transit gets only a search that drops it.
pub const FIXED_FACTORS: [Factor; 1] = [Factor::Transit];
/// Back-off factors that join the scenery in the cards' order but never score or color a card.
const UNSCORED_FACTORS: [Factor; 3] = [Factor::Shade, Factor::Hill, Factor::Familiar];

const SWEEP_STEPS: usize = 5;
const BREAKPOINT_SEARCHES: usize = 4;
// Lead on a factor, as a share of its graph max, that paints a card in that factor's color.
const COLOR_MARGIN: f64 = 0.15;

// Well under DIFFERENT_METERS, so the sample mean approximates the arc-length integral.
const SAMPLE_METERS: f64 = 20.0;
const METERS_PER_DEGREE_LAT: f64 = 111_320.0;

/// One card of a plan.
#[derive(Clone, Debug, PartialEq)]
pub struct PlannedRoute {
    /// The route.
    pub result: RouteResult,
    /// The weighted seconds of scenery it walks, absolute rather than a share.
    pub scenic_score: f64,
    /// The scenic score plus the weighted seconds of shade and history, less those of hills: the cards' order.
    pub order_score: f64,
    /// The factor it leads the other cards on, or None where nothing stands out.
    pub color_factor: Option<Factor>,
}

/// A plan's cards and what the planner did to find them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// The cards, best first.
    pub routes: Vec<PlannedRoute>,
    /// Per scored factor, in key order, the card that carries the most of it.
    pub best_by_factor: Vec<(Factor, usize)>,
    /// Searches run, memoized repeats excluded.
    pub searches: usize,
}

// Flat earth over a city is exact enough at tens of meters.
#[derive(Clone)]
pub(crate) struct Polyline {
    east: Vec<f64>,
    north: Vec<f64>,
}

pub(crate) fn project_route(result: &RouteResult, reference_lat: f64) -> Polyline {
    let meters_per_degree_lng = METERS_PER_DEGREE_LAT * libm::cos(reference_lat * PI / 180.0);
    Polyline {
        east: result
            .lngs
            .iter()
            .map(|lng| lng * meters_per_degree_lng)
            .collect(),
        north: result
            .lats
            .iter()
            .map(|lat| lat * METERS_PER_DEGREE_LAT)
            .collect(),
    }
}

// Samples by arc length, so a straight mile and a switchback of the same length weigh alike.
pub(crate) fn densify(line: &Polyline) -> Polyline {
    let Polyline { east, north } = line;
    let count = east.len();
    if count < 2 {
        return line.clone();
    }
    let mut spans = vec![0.0; count - 1];
    let mut total = 0.0;
    for segment in 0..count - 1 {
        spans[segment] = libm::hypot(
            east[segment + 1] - east[segment],
            north[segment + 1] - north[segment],
        );
        total += spans[segment];
    }
    if total == 0.0 {
        return Polyline {
            east: east[..1].to_vec(),
            north: north[..1].to_vec(),
        };
    }
    let steps = (total / SAMPLE_METERS).ceil() as usize;
    let mut sample_east = vec![0.0; steps + 1];
    let mut sample_north = vec![0.0; steps + 1];
    let mut segment = 0;
    let mut walked = 0.0; // arc length at the start of `segment`
    for step in 0..=steps {
        let along = (total * step as f64) / steps as f64;
        while segment < count - 2 && walked + spans[segment] < along {
            walked += spans[segment];
            segment += 1;
        }
        let share = if spans[segment] > 0.0 {
            (along - walked) / spans[segment]
        } else {
            0.0
        };
        sample_east[step] = east[segment] + (east[segment + 1] - east[segment]) * share;
        sample_north[step] = north[segment] + (north[segment + 1] - north[segment]) * share;
    }
    Polyline {
        east: sample_east,
        north: sample_north,
    }
}

fn segment_distance(east: f64, north: f64, line: &Polyline, segment: usize) -> f64 {
    let from_east = line.east[segment];
    let from_north = line.north[segment];
    let run_east = line.east[segment + 1] - from_east;
    let run_north = line.north[segment + 1] - from_north;
    let squared = run_east * run_east + run_north * run_north;
    let along = if squared > 0.0 {
        let projected =
            ((east - from_east) * run_east + (north - from_north) * run_north) / squared;
        1_f64.min(0_f64.max(projected))
    } else {
        0.0
    };
    libm::hypot(
        east - (from_east + run_east * along),
        north - (from_north + run_north * along),
    )
}

// Seeds from the previous sample's nearest segment and box-tests; neither changes the answer.
fn mean_distance(samples: &Polyline, line: &Polyline, limit: f64) -> f64 {
    let count = samples.east.len();
    if count == 0 || line.east.is_empty() {
        return 0.0;
    }
    let segments = line.east.len() - 1;
    if segments == 0 {
        let mut total = 0.0;
        for sample in 0..count {
            total += libm::hypot(
                samples.east[sample] - line.east[0],
                samples.north[sample] - line.north[0],
            );
        }
        return total / count as f64;
    }
    let mut total = 0.0;
    let mut nearest = 0; // the segment the previous sample came closest to
    for sample in 0..count {
        let east = samples.east[sample];
        let north = samples.north[sample];
        let mut best = segment_distance(east, north, line, nearest);
        for segment in 0..segments {
            let from_east = line.east[segment];
            let from_north = line.north[segment];
            let to_east = line.east[segment + 1];
            let to_north = line.north[segment + 1];
            if east - from_east.max(to_east) > best
                || from_east.min(to_east) - east > best
                || north - from_north.max(to_north) > best
                || from_north.min(to_north) - north > best
            {
                continue;
            }
            let apart = segment_distance(east, north, line, segment);
            if apart < best {
                best = apart;
                nearest = segment;
            }
        }
        total += best;
        if total >= count as f64 * limit {
            return f64::INFINITY;
        }
    }
    total / count as f64
}

pub(crate) struct Sampled {
    pub(crate) line: Polyline,
    pub(crate) samples: Polyline,
}

// Infinite once the two halves prove the average exceeds `limit`.
pub(crate) fn line_distance_meters(left: &Sampled, right: &Sampled, limit: f64) -> f64 {
    let there = mean_distance(&left.samples, &right.line, 2.0 * limit);
    if !there.is_finite() {
        return there;
    }
    let back = mean_distance(&right.samples, &left.line, 2.0 * limit - there);
    if back.is_finite() {
        (there + back) / 2.0
    } else {
        back
    }
}

// Null for the factors `RouteFactors` carries no mean for.
fn factor_mean(result: &RouteResult, factor: Factor) -> Option<f64> {
    result.factors.get(factor)
}

fn factor_seconds(result: &RouteResult, factor: Factor) -> f64 {
    result.factor_seconds.get(factor).unwrap_or(0.0)
}

// The seconds the cost prices a factor on, where that differs from what its chip reads.
fn priced_seconds(result: &RouteResult, factor: Factor) -> f64 {
    match factor {
        Factor::Transit => result.transit_seconds,
        Factor::Shade => result.priced_seconds.shade,
        Factor::Hill => result.priced_seconds.hill,
        Factor::Familiar => result.priced_seconds.familiar,
        _ => factor_seconds(result, factor),
    }
}

/// `Math.max`, which a NaN poisons.
fn js_max(left: f64, right: f64) -> f64 {
    if left.is_nan() || right.is_nan() {
        f64::NAN
    } else {
        left.max(right)
    }
}

pub(crate) struct Pooled {
    pub(crate) sampled: Sampled,
    pub(crate) result: RouteResult,
    // Counts legs, not lines: one subway ride is the same trip as any other, whatever line it is.
    pub(crate) ride_signature: (usize, usize),
}

// Cached, since a pair costs a walk down both polylines and selection asks the same pairs repeatedly.
#[derive(Default)]
struct Separation {
    meters: HashMap<(usize, usize), f64>,
    different: HashMap<(usize, usize), bool>,
}

impl Separation {
    fn key(left: usize, right: usize) -> (usize, usize) {
        (left.min(right), left.max(right))
    }

    fn exact(&mut self, pool: &[Pooled], left: usize, right: usize) -> f64 {
        let key = Self::key(left, right);
        if let Some(&known) = self.meters.get(&key) {
            known
        } else {
            let apart =
                line_distance_meters(&pool[left].sampled, &pool[right].sampled, f64::INFINITY);
            self.meters.insert(key, apart);
            self.different.insert(key, apart >= DIFFERENT_METERS);
            apart
        }
    }

    // Floored at DIFFERENT_METERS for pairs that ride differently, so the widest distinct pair still wins.
    fn meters(&mut self, pool: &[Pooled], left: usize, right: usize) -> f64 {
        let apart = self.exact(pool, left, right);
        if pool[left].ride_signature == pool[right].ride_signature {
            apart
        } else {
            apart.max(DIFFERENT_METERS)
        }
    }

    fn differ(&mut self, pool: &[Pooled], left: usize, right: usize) -> bool {
        if pool[left].ride_signature != pool[right].ride_signature {
            return true;
        }
        let key = Self::key(left, right);
        if let Some(&settled) = self.different.get(&key) {
            settled
        } else {
            let apart =
                line_distance_meters(&pool[left].sampled, &pool[right].sampled, DIFFERENT_METERS);
            let differs = apart >= DIFFERENT_METERS;
            if apart.is_finite() {
                self.meters.insert(key, apart);
            }
            self.different.insert(key, differs);
            differs
        }
    }
}

// Scores count higher as better; routes equal on every key are the same offer twice, and the earlier one stands.
pub(crate) fn undominated(travel_seconds: &[f64], scores: &[&[f64]]) -> Vec<usize> {
    let negated: Vec<f64> = travel_seconds.iter().map(|seconds| -seconds).collect();
    let mut keys: Vec<&[f64]> = vec![&negated];
    keys.extend_from_slice(scores);
    let mut kept = Vec::new();
    for candidate in 0..travel_seconds.len() {
        let mut dominated = false;
        for rival in 0..travel_seconds.len() {
            if dominated {
                break;
            }
            if rival != candidate {
                let worse = keys.iter().any(|key| key[rival] < key[candidate]);
                let better = keys.iter().any(|key| key[rival] > key[candidate]);
                dominated = !worse && (better || rival < candidate);
            }
        }
        if !dominated {
            kept.push(candidate);
        }
    }
    kept
}

// Searched depth-first, not built greedily, since a greedy first pick can block a better pair.
struct CardSearch<'a> {
    separations: &'a [Vec<f64>],
    travel_seconds: &'a [f64],
    compatible: Vec<Vec<bool>>,
    picked: Vec<usize>,
    best: Vec<usize>,
    best_separation: f64,
    best_seconds: f64,
}

impl CardSearch<'_> {
    fn extend(&mut self, from: usize, closest: f64, seconds: f64) {
        let count = self.separations.len();
        if !self.picked.is_empty() {
            let better = self.picked.len() > self.best.len()
                || (self.picked.len() == self.best.len()
                    && (closest > self.best_separation
                        || (closest == self.best_separation && seconds < self.best_seconds)));
            if better {
                self.best = self.picked.clone();
                self.best_separation = closest;
                self.best_seconds = seconds;
            }
        }
        let reachable = (MAX_CARDS - 1).min(self.picked.len() + count - from);
        let hopeless = reachable < self.best.len()
            || (reachable == self.best.len() && closest < self.best_separation);
        if !hopeless && self.picked.len() + 1 < MAX_CARDS {
            for next in from..count {
                let fits = self.compatible[0][next]
                    && self
                        .picked
                        .iter()
                        .all(|&taken| self.compatible[taken][next]);
                if fits {
                    let mut widened = closest.min(self.separations[0][next]);
                    for &taken in &self.picked {
                        widened = widened.min(self.separations[taken][next]);
                    }
                    self.picked.push(next);
                    self.extend(next + 1, widened, seconds + self.travel_seconds[next]);
                    self.picked.pop();
                }
            }
        }
    }
}

/// The cards to show, as indices into `separations`: the first route and the widest set beside it.
pub(crate) fn select_cards(separations: &[Vec<f64>], travel_seconds: &[f64]) -> Vec<usize> {
    let compatible = separations
        .iter()
        .map(|row| row.iter().map(|&apart| apart >= DIFFERENT_METERS).collect())
        .collect();
    let mut search = CardSearch {
        separations,
        travel_seconds,
        compatible,
        picked: Vec::new(),
        best: Vec::new(),
        best_separation: 0.0,
        best_seconds: 0.0,
    };
    search.extend(1, f64::INFINITY, 0.0);
    let mut cards = vec![0];
    cards.extend(search.best);
    cards
}

// The bound only falls as the weights rise, so this bisects; it costs no searches.
fn solve_scale(bound_at: impl Fn(f64) -> f64, target: f64) -> f64 {
    let mut low = 0.0;
    let mut high = 1.0;
    for _ in 0..40 {
        let middle = (low + high) / 2.0;
        if bound_at(middle) > target {
            low = middle;
        } else {
            high = middle;
        }
    }
    (low + high) / 2.0
}

/// A weight vector as the planner memoizes it: every weight and switch, -0 read as 0 as JSON writes it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct WeightsKey([u64; 15], [bool; 4]);

impl WeightsKey {
    fn of(weights: &Weights) -> Self {
        let values = Factor::BY_KEY.map(|factor| {
            let value = weights.get(factor);
            if value == 0.0 { 0.0 } else { value }.to_bits()
        });
        Self(values, weights.switches())
    }
}

/// The planner's state across its searches.
#[derive(Default)]
pub(crate) struct Planner {
    pub(crate) pool: Vec<Pooled>,
    by_signature: HashMap<Vec<usize>, usize>,
    by_weights: HashMap<WeightsKey, Option<usize>>,
    pub(crate) searches: usize,
    reference_lat: f64,
    separation: Separation,
}

impl Planner {
    async fn run(
        &mut self,
        router: &mut Router,
        start: &Snap,
        dest: &Snap,
        candidate: &Weights,
    ) -> Option<usize> {
        let key = WeightsKey::of(candidate);
        if let Some(&memoized) = self.by_weights.get(&key) {
            return memoized;
        }
        self.searches += 1;
        let found = router.search(start, dest, candidate);
        pause().await;
        let Some(result) = found else {
            self.by_weights.insert(key, None);
            return None;
        };
        if self.pool.is_empty() && !result.lats.is_empty() {
            self.reference_lat = result.lats[0];
        }
        let signature: Vec<usize> = result.steps.iter().map(|step| step.edge).collect();
        if let Some(&seen) = self.by_signature.get(&signature) {
            self.by_weights.insert(key, Some(seen));
            return Some(seen);
        }
        let line = project_route(&result, self.reference_lat);
        let samples = densify(&line);
        let index = self.pool.len();
        self.pool.push(Pooled {
            ride_signature: (result.rides.len(), result.ferries.len()),
            result,
            sampled: Sampled { line, samples },
        });
        self.by_signature.insert(signature, index);
        self.by_weights.insert(key, Some(index));
        Some(index)
    }

    fn differs(&mut self, left: usize, right: usize) -> bool {
        self.separation.differ(&self.pool, left, right)
    }
}

impl Router {
    /// Plans the cards for a trip under the prepared fields, as the web's `planRoutes`.
    /// `preview` gets the first card's route as soon as it is found, before the sweep. Pauses after
    /// each search.
    pub(crate) async fn plan_routes(
        &mut self,
        start: &Snap,
        dest: &Snap,
        weights: &Weights,
        preview: &mut dyn FnMut(&RouteResult),
    ) -> Plan {
        let factor_max: HashMap<Factor, f64> = Factor::BY_KEY
            .into_iter()
            .map(|factor| (factor, self.network().discount_max(factor)))
            .collect();
        let mut planner = Planner::default();

        let Some(max_route) = planner.run(self, start, dest, weights).await else {
            return Plan {
                searches: planner.searches,
                ..Plan::default()
            };
        };
        preview(&planner.pool[max_route].result);

        let backed_off: Vec<Factor> = Factor::BY_KEY
            .into_iter()
            .filter(|factor| !FIXED_FACTORS.contains(factor) && weights.get(*factor) != 0.0)
            .collect();
        let scaled = |scale: f64| {
            let mut next = *weights;
            for &factor in &backed_off {
                next.set(factor, weights.get(factor) * scale);
            }
            next
        };

        let zero_route = planner.run(self, start, dest, &scaled(0.0)).await;
        // The baseline's transit penalty can leave it walking from a station, so also ask with nothing priced.
        planner
            .run(
                self,
                start,
                dest,
                &Weights {
                    transit: 0.0,
                    ..scaled(0.0)
                },
            )
            .await;

        // A lens of penalties alone moves the bound not at all, so the weight scale is stepped instead.
        let open_bound = self.network().min_multiplier(&scaled(0.0));
        let full_bound = self.network().min_multiplier(weights);
        let mut samples: Vec<(f64, Option<usize>)> = vec![(0.0, zero_route)];
        for step in 1..SWEEP_STEPS {
            let share = step as f64 / SWEEP_STEPS as f64;
            let mut scale = share;
            if open_bound - full_bound > 1e-9 {
                let network = self.network();
                scale = solve_scale(
                    |scale| network.min_multiplier(&scaled(scale)),
                    open_bound - share * (open_bound - full_bound),
                );
            }
            samples.push((scale, planner.run(self, start, dest, &scaled(scale)).await));
        }
        samples.push((1.0, Some(max_route)));

        if let Some(zero_route) = zero_route {
            let mut low = 0.0;
            let mut high = -1.0;
            for &(scale, route) in &samples {
                match route {
                    Some(route) if planner.differs(route, zero_route) => {
                        high = scale;
                        break;
                    }
                    Some(_) => low = scale,
                    None => {}
                }
            }
            if high >= 0.0 {
                for _ in 0..BREAKPOINT_SEARCHES {
                    let middle = (low + high) / 2.0;
                    let route = planner.run(self, start, dest, &scaled(middle)).await;
                    if route.is_some_and(|route| planner.differs(route, zero_route)) {
                        high = middle;
                    } else {
                        low = middle;
                    }
                }
            }
        }

        // A path's cost is affine in one weight, so a route winning at both ends of an interval wins throughout.
        let mut drop_axes = backed_off.clone();
        if weights.transit != 0.0 {
            drop_axes.push(Factor::Transit);
        }
        for factor in drop_axes {
            let mut dropped = *weights;
            dropped.set(factor, 0.0);
            planner.run(self, start, dest, &dropped).await;
        }
        if !weights.allow_sheds {
            let sheds = Weights {
                allow_sheds: true,
                ..*weights
            };
            planner.run(self, start, dest, &sheds).await;
        }
        let max_steps = &planner.pool[max_route].result.steps;
        let rides = max_steps.iter().any(|step| step.kind == EdgeKind::Ride);
        let crosses = max_steps
            .iter()
            .any(|step| step.kind == EdgeKind::Ferry || step.kind == EdgeKind::Ride);
        // A lens pricing no ride (Rain) never backs off into walking, so ask for the walk outright.
        if weights.transit == 0.0 && weights.allow_transit && rides {
            let walk = Weights {
                allow_transit: false,
                ..*weights
            };
            planner.run(self, start, dest, &walk).await;
        }
        // Barring a crossing is a switch, not a weight, so no back-off axis reaches the surface-only walk.
        if crosses {
            let surface = Weights {
                allow_ferries: false,
                allow_transit: false,
                ..*weights
            };
            planner.run(self, start, dest, &surface).await;
        }

        planner.finish(weights, max_route, &backed_off, &factor_max)
    }
}

impl Planner {
    pub(crate) fn finish(
        mut self,
        weights: &Weights,
        max_route: usize,
        backed_off: &[Factor],
        factor_max: &HashMap<Factor, f64>,
    ) -> Plan {
        // Penalties are never scored: a card's scenery is what a route has, not what it avoided.
        let max_result = &self.pool[max_route].result;
        let scored: Vec<Factor> = backed_off
            .iter()
            .copied()
            .filter(|&factor| {
                factor.is_scenic()
                    && !UNSCORED_FACTORS.contains(&factor)
                    && factor_mean(max_result, factor).is_some()
            })
            .collect();
        let scenic_scores: Vec<f64> = self
            .pool
            .iter()
            .map(|pooled| {
                let mut total = 0.0;
                for &factor in &scored {
                    total += weights.get(factor) * factor_seconds(&pooled.result, factor);
                }
                total
            })
            .collect();
        // Penalties go unscored but every search priced them, so a route only they favor still stands.
        let unscored: Vec<Factor> = Factor::BY_KEY
            .into_iter()
            .filter(|factor| weights.get(*factor) != 0.0 && !scored.contains(factor))
            .collect();
        let signed_total = |result: &RouteResult, factors: &[Factor]| {
            let mut total = 0.0;
            for &factor in factors {
                let priced = weights.get(factor) * priced_seconds(result, factor);
                total += if factor.is_penalty() { -priced } else { priced };
            }
            total
        };
        let penalty_scores: Vec<f64> = self
            .pool
            .iter()
            .map(|pooled| signed_total(&pooled.result, &unscored))
            .collect();
        // What a route avoids has no say in the order: most scenic first, most direct last.
        let order_scores: Vec<f64> = self
            .pool
            .iter()
            .zip(&scenic_scores)
            .map(|(pooled, scenic)| scenic + signed_total(&pooled.result, &UNSCORED_FACTORS))
            .collect();
        let travel: Vec<f64> = self
            .pool
            .iter()
            .map(|pooled| pooled.result.travel_seconds)
            .collect();
        let survivors = undominated(&travel, &[&scenic_scores, &penalty_scores]);

        let mut candidates = vec![max_route];
        candidates.extend(survivors.into_iter().filter(|&index| index != max_route));
        let separations: Vec<Vec<f64>> = candidates
            .iter()
            .map(|&left| {
                candidates
                    .iter()
                    .map(|&right| {
                        if left == right {
                            0.0
                        } else {
                            self.separation.meters(&self.pool, left, right)
                        }
                    })
                    .collect()
            })
            .collect();
        let candidate_seconds: Vec<f64> = candidates.iter().map(|&index| travel[index]).collect();
        let chosen: Vec<usize> = select_cards(&separations, &candidate_seconds)
            .into_iter()
            .map(|card| candidates[card])
            .collect();

        let mut routes: Vec<(usize, Option<Factor>)> = chosen
            .iter()
            .map(|&pooled| {
                let mut color_factor = None;
                if scored.len() > 1 && chosen.len() > 1 {
                    let mut best_margin = 0.0;
                    for &factor in &scored {
                        let mut rivals = 0.0;
                        for &other in &chosen {
                            if other != pooled {
                                rivals = js_max(
                                    rivals,
                                    factor_mean(&self.pool[other].result, factor).unwrap_or(0.0),
                                );
                            }
                        }
                        let max = factor_max.get(&factor).copied().unwrap_or(0.0);
                        let margin = (factor_mean(&self.pool[pooled].result, factor)
                            .unwrap_or(0.0)
                            - rivals)
                            / if max == 0.0 || max.is_nan() { 1.0 } else { max };
                        if margin > best_margin {
                            best_margin = margin;
                            color_factor = Some(factor);
                        }
                    }
                    if best_margin < COLOR_MARGIN {
                        color_factor = None;
                    }
                }
                (pooled, color_factor)
            })
            .collect();
        // One place, because the owner wants to try other orders.
        routes.sort_by(|&(left, _), &(right, _)| {
            let by_score = order_scores[right] - order_scores[left];
            let order = if by_score != 0.0 && !by_score.is_nan() {
                by_score
            } else {
                travel[left] - travel[right]
            };
            order.partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal)
        });

        let best_by_factor = scored
            .iter()
            .map(|&factor| {
                let mut best_index = 0;
                let mut best_value = f64::NEG_INFINITY;
                for (index, &(pooled, _)) in routes.iter().enumerate() {
                    let value = factor_mean(&self.pool[pooled].result, factor).unwrap_or(0.0);
                    if value > best_value {
                        best_value = value;
                        best_index = index;
                    }
                }
                (factor, best_index)
            })
            .collect();

        let searches = self.searches;
        let mut results: Vec<Option<RouteResult>> = self
            .pool
            .into_iter()
            .map(|pooled| Some(pooled.result))
            .collect();
        Plan {
            routes: routes
                .into_iter()
                .map(|(pooled, color_factor)| PlannedRoute {
                    result: results[pooled].take().expect("each card once"),
                    scenic_score: scenic_scores[pooled],
                    order_score: order_scores[pooled],
                    color_factor,
                })
                .collect(),
            best_by_factor,
            searches,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_first_of_equal_routes_and_drops_the_dominated() {
        let travel = [100.0, 100.0, 90.0, 120.0];
        let scores = [5.0, 5.0, 4.0, 6.0];
        assert_eq!(undominated(&travel, &[&scores]), vec![0, 2, 3]);
    }

    #[test]
    fn picks_the_widest_compatible_set() {
        let separations = vec![
            vec![0.0, 60.0, 80.0, 10.0],
            vec![60.0, 0.0, 70.0, 90.0],
            vec![80.0, 70.0, 0.0, 55.0],
            vec![10.0, 90.0, 55.0, 0.0],
        ];
        assert_eq!(
            select_cards(&separations, &[1.0, 2.0, 3.0, 4.0]),
            vec![0, 1, 2]
        );
    }
}
