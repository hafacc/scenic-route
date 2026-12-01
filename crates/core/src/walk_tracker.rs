//! Turns location fixes into street sightings: a port of web/src/walks/tracker.ts, plus the
//! per-fix step `web/components/map-shell.svelte` takes through the tracker and the gap filler.

use std::collections::HashMap;

use crate::graph::Graph;
use crate::snap::{LatLng, SnapIndex, haversine_meters, project_to_edge};
use crate::walk_gaps::WalkGaps;

/// Wider than a street's two pavements are apart, so a vaguer fix can't say which side.
pub const MAX_ACCURACY_METERS: f64 = 30.0;
/// Outside this the fix is in a building, a park lawn or a car park, not on a street.
pub const MATCH_METERS: f64 = 20.0;
/// A brisk walk or a jog; past it the fix is a bike, a bus or a car.
pub const MAX_WALK_METERS_PER_SECOND: f64 = 3.0;
/// A street seen again inside this is the same pass, however the fixes jitter between edges.
pub const PASS_MS: f64 = 10.0 * 60.0 * 1000.0;
/// Share of a street one pass must cover to count, so passing its end or crossing it doesn't.
pub const COVER_SHARE: f64 = 0.5;
/// About how far a still fix wanders along a street; a shorter street must be walked end to end.
pub const MIN_COVER_METERS: f64 = 15.0;

/// One location fix.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkFix {
    /// Degrees north.
    pub lat: f64,
    /// Degrees east.
    pub lng: f64,
    /// Meters, as the device reports it.
    pub accuracy: f64,
    /// Meters per second, where the device reports it.
    pub speed: Option<f64>,
    /// Epoch ms.
    pub at: f64,
}

impl WalkFix {
    // Sharp enough to say which side of a street it is on; a NaN accuracy is not.
    pub(crate) fn sharp(&self) -> bool {
        self.accuracy <= MAX_ACCURACY_METERS
    }

    pub(crate) fn point(&self) -> LatLng {
        LatLng {
            lat: self.lat,
            lng: self.lng,
        }
    }
}

// The stretch of one street covered this pass, in meters from its a end.
#[derive(Clone, Copy, Debug)]
struct Pass {
    from: f64,
    to: f64,
    // Epoch ms of the latest fix on it.
    at: f64,
    counted: bool,
}

/// Which streets the fixes walk: half a street (or 15 m) covered in one pass counts it once.
#[derive(Clone, Debug, Default)]
pub struct WalkTracker {
    last: Option<WalkFix>,
    // The last fix and its edge, if it matched a street.
    previous: Option<(WalkFix, usize)>,
    passes: HashMap<u64, Pass>,
}

impl WalkTracker {
    /// The durable keys this fix finishes covering; none for a fix that says nothing about walking
    /// a street.
    pub fn observe(&mut self, fix: &WalkFix, graph: &Graph, index: &SnapIndex) -> Vec<u64> {
        let previous = self.previous.take();
        if !fix.sharp() {
            return Vec::new();
        }
        let last = self.last.replace(*fix);
        if too_fast(fix, last.as_ref()) {
            return Vec::new();
        }
        let Some((matched, _, _)) = index.nearest_edge(graph, fix.point(), MATCH_METERS) else {
            return Vec::new();
        };
        if graph.durable_key(matched).is_none() {
            return Vec::new();
        }
        self.previous = Some((*fix, matched));
        self.expire(fix.at);
        let bridge = previous.filter(|(before, _)| fix.at - before.at < PASS_MS);
        // The step from the last fix runs along whichever of the two streets both fixes sit on.
        let edges = match bridge {
            Some((_, edge)) if edge != matched => vec![edge, matched],
            _ => vec![matched],
        };
        let mut counted = Vec::new();
        for edge in edges {
            let (here, _, distance) = project_to_edge(graph, edge, fix.point());
            if distance > MATCH_METERS {
                continue;
            }
            let (mut from, mut to) = (here, here);
            if let Some((before, _)) = bridge {
                let (there, _, distance) = project_to_edge(graph, edge, before.point());
                if distance <= MATCH_METERS {
                    from = from.min(there);
                    to = to.max(there);
                }
            }
            let Some(key) = graph.durable_key(edge) else {
                continue;
            };
            let covered = self
                .passes
                .entry(key)
                .and_modify(|pass| {
                    pass.from = pass.from.min(from);
                    pass.to = pass.to.max(to);
                    pass.at = fix.at;
                })
                .or_insert(Pass {
                    from,
                    to,
                    at: fix.at,
                    counted: false,
                });
            let length = graph.length(edge);
            let needed = length.min((COVER_SHARE * length).max(MIN_COVER_METERS));
            // Lengths are single precision, so a walk end to end rounds back to the whole length.
            if !covered.counted && f64::from((covered.to - covered.from) as f32) >= needed {
                covered.counted = true;
                counted.push(key);
            }
        }
        counted
    }

    /// The keys this pass hasn't counted yet, now counted whole; a gap's fill goes through here.
    pub fn fresh(&mut self, keys: &[u64], at: f64) -> Vec<u64> {
        self.expire(at);
        let counted: Vec<u64> = keys
            .iter()
            .copied()
            .filter(|key| !self.passes.get(key).is_some_and(|pass| pass.counted))
            .collect();
        for &key in &counted {
            let pass = self.passes.entry(key).or_insert(Pass {
                from: f64::INFINITY,
                to: f64::NEG_INFINITY,
                at,
                counted: true,
            });
            pass.at = at;
            pass.counted = true;
        }
        counted
    }

    fn expire(&mut self, at: f64) {
        self.passes.retain(|_, pass| at - pass.at < PASS_MS);
    }
}

// The device's own speed where it has one; else the pace since the last fix.
fn too_fast(fix: &WalkFix, previous: Option<&WalkFix>) -> bool {
    match (fix.speed.filter(|speed| speed.is_finite()), previous) {
        (Some(speed), _) => speed > MAX_WALK_METERS_PER_SECOND,
        (None, Some(previous)) if fix.at > previous.at => {
            let meters = haversine_meters(previous.lat, previous.lng, fix.lat, fix.lng);
            meters / ((fix.at - previous.at) / 1000.0) > MAX_WALK_METERS_PER_SECOND
        }
        (None, _) => false,
    }
}

/// One walk's matcher: each fix through the tracker, then the gap before it through the gap
/// filler, as the web's page feeds them.
#[derive(Clone, Debug, Default)]
pub struct WalkMatcher {
    tracker: WalkTracker,
    gaps: WalkGaps,
}

impl WalkMatcher {
    /// The durable keys to count for this fix: the streets it finishes covering, then those the
    /// silence before it must have crossed that this pass hasn't counted.
    pub fn observe(&mut self, fix: &WalkFix, graph: &Graph, index: &SnapIndex) -> Vec<u64> {
        let mut keys = self.tracker.observe(fix, graph, index);
        let gap = self.gaps.observe(fix, graph, index);
        keys.extend(self.tracker.fresh(&gap, fix.at));
        keys
    }
}
