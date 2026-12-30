//! Walk familiarity: per-edge bytes from this device's walk records; a port of
//! web/src/routing/familiar.ts.

use std::collections::HashMap;

use crate::graph::Graph;
use crate::js::js_round;

/// A month: a street walked daily stays wholly familiar, one walked once halves each month.
pub const WALK_HALF_LIFE_MS: f64 = 30.0 * 24.0 * 60.0 * 60.0 * 1000.0;
/// Half the multiplier's room, so a familiar street costs at least half and a known one at most 1.5x.
pub const FAMILIAR_REACH: f64 = 0.5;
/// Below this a record is a ghost of one walk four months gone, and is dropped on write.
pub const FORGOTTEN_WEIGHT: f64 = 0.05;
/// How long the apps keep a street not walked again: six months (183 days), whatever its weight.
pub const WALK_KEEP_MS: f64 = 183.0 * 24.0 * 60.0 * 60.0 * 1000.0;

/// An exponentially decaying count of walks along one street, decayed lazily from `at`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkRecord {
    /// The count as of `at`.
    pub weight: f64,
    /// Epoch ms the weight was last brought forward.
    pub at: f64,
}

impl WalkRecord {
    /// The weight decayed to `now`.
    pub fn decayed(&self, now: f64) -> f64 {
        let elapsed = 0_f64.max(now - self.at);
        self.weight * libm::pow(2.0, -elapsed / WALK_HALF_LIFE_MS)
    }

    /// One more sighting at `now`, counted after decaying what was there.
    pub fn sighted(record: Option<&Self>, now: f64) -> Self {
        Self {
            weight: record.map_or(0.0, |record| record.decayed(now)) + 1.0,
            at: now,
        }
    }
}

/// Counts one sighting of the street `key` at `now`, first dropping every record faded under
/// [`FORGOTTEN_WEIGHT`], so a region's records stay the size of what is still remembered (the
/// web's `WalkHistory.record`).
pub fn record_walk(records: &mut HashMap<u64, WalkRecord>, key: u64, now: f64) {
    records.retain(|_, record| record.decayed(now) >= FORGOTTEN_WEIGHT);
    let next = WalkRecord::sighted(records.get(&key), now);
    records.insert(key, next);
}

/// Familiarity in [0, 1]: whole after one recent walk, which more walks only keep from fading.
pub fn familiarity(weight: f64) -> f64 {
    weight.min(1.0)
}

/// The familiarity byte, capped at 254 like the baked attributes so no edge is ever free.
pub fn familiar_byte(weight: f64) -> u8 {
    js_round(familiarity(weight) * 255.0).min(254.0) as u8
}

/// The per-edge familiarity bytes the cost model reads.
#[derive(Clone, Debug, PartialEq)]
pub struct FamiliarField {
    edges: Vec<u8>,
    max: f64,
}

impl FamiliarField {
    /// The field from records keyed by durable key, decayed to `now`; None when nothing is familiar.
    pub fn build(graph: &Graph, records: &HashMap<u64, WalkRecord>, now: f64) -> Option<Self> {
        if records.is_empty() {
            return None;
        }
        let mut edges = vec![0_u8; graph.edge_count()];
        let mut max = 0;
        for (edge, byte) in edges.iter_mut().enumerate() {
            if let Some(record) = graph.durable_key(edge).and_then(|key| records.get(&key)) {
                *byte = familiar_byte(record.decayed(now));
                max = max.max(*byte);
            }
        }
        (max != 0).then(|| Self {
            edges,
            max: f64::from(max) / 255.0,
        })
    }

    /// The field from per-edge familiarity bytes already built, as the web's page sends them; None
    /// when nothing is familiar.
    pub fn from_bytes(edges: Vec<u8>) -> Option<Self> {
        let max = edges.iter().copied().max().unwrap_or(0);
        (max != 0).then(|| Self {
            edges,
            max: f64::from(max) / 255.0,
        })
    }

    /// The edge's familiarity byte, 0..254.
    #[inline]
    pub fn byte(&self, edge: usize) -> u8 {
        self.edges[edge]
    }

    /// The discount attribute the cost model prices: the byte's share of `FAMILIAR_REACH`.
    #[inline]
    pub fn attr(&self, edge: usize) -> f64 {
        (FAMILIAR_REACH * f64::from(self.edges[edge])) / 255.0
    }

    /// The greatest attribute, the clip floor's input.
    pub fn max_attr(&self) -> f64 {
        FAMILIAR_REACH * self.max
    }
}
