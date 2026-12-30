// The weights a route is asked for, as crates/core/src/cost.rs prices them: cost is effective
// seconds, and A* is admissible only while discount attributes are < 1 and |w| <= 1.

// w must stay <= 1 or a discount floor (1 - w*max) goes negative and breaks A*.
export const MAX_TREE_WEIGHT = 1;
export const DEFAULT_TREE_WEIGHT = 0.8;
// At w = 1 a ferry still costs FERRY_FLOOR of its duration, so the search can't loop one for credit.
export const MAX_FERRY_WEIGHT = 1;
export const DEFAULT_FERRY_WEIGHT = 0.1;
export const MAX_LANDMARK_WEIGHT = 1;
export const DEFAULT_LANDMARK_WEIGHT = 0.1;
export const MAX_ART_WEIGHT = 1;
export const DEFAULT_ART_WEIGHT = 0.1;
// Measured over 300 trips per city: 3 removes ~90% of attainable highway frontage for 6% more walking.
// Measured when only motorways and trunks counted, before lesser roads were graded in; re-measure.
export const MAX_HIGHWAY_WEIGHT = 3;
// Measured on Potrero Hill: 1 still climbed a 12% block; past 5 routes go a long way round.
export const MAX_HILL_WEIGHT = 5;

// 15 on the slider's grid; 0.5 moved 64% of seeded highway trips for 1.6% more walking, so re-measure.
export const DEFAULT_HIGHWAY_WEIGHT = 0.45;
// Hill time is already charged by the grade-adjusted walking speed; this is only how much you mind one.
export const DEFAULT_HILL_WEIGHT = 0;
export const MAX_COMMERCIAL_WEIGHT = 1;
export const DEFAULT_COMMERCIAL_WEIGHT = 0.1;
// Near-binary attribute, so at w = 1 an in-district meter is nearly free; still admissible below 254.
export const MAX_HISTORIC_WEIGHT = 1;
export const DEFAULT_HISTORIC_WEIGHT = 0.1;
// The bake's land mask, not the structure flag, tells a bridge over water from one over a rail yard.
export const MAX_BRIDGE_WEIGHT = 1;
export const DEFAULT_BRIDGE_WEIGHT = 0.1;
// Over 234 industrial trips, 1 removed only 40% of frontage; 5 removes 70% for 14.5% more walking.
export const MAX_INDUSTRIAL_WEIGHT = 5;
// At the max a walkable trip is walked, but a rail-length trip still rides.
export const MAX_TRANSIT_WEIGHT = 3;
export const DEFAULT_TRANSIT_WEIGHT = MAX_TRANSIT_WEIGHT;
// 0.5 moves under half the seeded trips; 1 moves 63% for 3.6% more walking.
export const DEFAULT_INDUSTRIAL_WEIGHT = 1;
// |w| <= 1 keeps the shade factor's floor (1 - |w|*maxAbsAttr) positive since maxAbsAttr < 1.
export const MAX_SHADE_WEIGHT = 1;
export const DEFAULT_SHADE_WEIGHT = 0;
export const MAX_SHELTER_WEIGHT = 1;
export const DEFAULT_SHELTER_WEIGHT = 0;
// Five like industrial, so the slider can walk a long way round a street of planes in flower.
export const MAX_POLLEN_WEIGHT = 5;
export const DEFAULT_POLLEN_WEIGHT = 0;
// Signed like shade; FAMILIAR_REACH in ./familiar.ts keeps the multiplier between 0.5 and 1.5.
export const MAX_FAMILIAR_WEIGHT = 1;
export const DEFAULT_FAMILIAR_WEIGHT = 0;

// The single list of switches, so the cache's staleness check can't miss one.
export const GATE_KEYS = [
  "allowSheds",
  "allowFerries",
  "allowCrossings",
] as const;

export type GateKey = (typeof GATE_KEYS)[number];

// Not a gate or a weight: the planner shuts it for the walk-only candidate.
export const INTERNAL_FLAGS = ["allowTransit"] as const;

export type InternalFlag = (typeof INTERNAL_FLAGS)[number];

// Factors that price what they touch (1 + w*attr), so the A* lower bound never sees one.
export const PENALTY_KEYS = [
  "highway",
  "hill",
  "industrial",
  "pollen",
  "transit",
] as const;

export interface RouteWeights {
  tree: number;
  ferry: number;
  landmark: number;
  art: number;
  highway: number;
  // Absolute grade, so a hill costs the same up or down.
  hill: number;
  commercial: number;
  // Counted per side, so both sides cost twice one.
  industrial: number;
  // Independent of `landmark`, which prices passing an individual monument.
  historic: number;
  bridge: number;
  shade: number; // signed sun/shade preference in [-1, 1]; positive prefers sun, negative shade
  shelter: number; // preference for cover overhead in the rain: decks and canopy
  familiar: number; // signed in [-1, 1]; positive prefers streets this device saw you walk, negative new ones
  // The day's tree pollen along the edge, from the trees the map's legend has switched on.
  pollen: number;
  transit: number;
  allowFerries: boolean;
  // Not a reader's switch: the planner turns it off so a no-ride lens still offers the walk.
  allowTransit: boolean;
  allowSheds: boolean; // false routes around scaffolding, at a large per-meter penalty
  // False prices every crossing far above its time, which stops a route zigzagging for the shady side.
  allowCrossings: boolean;
}
