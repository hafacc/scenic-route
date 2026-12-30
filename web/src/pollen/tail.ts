// The wind's tail the map's shader draws (src/tiles/pollen.ts); the router's copy in
// crates/core/src/pollen_wind.rs must match, so what a route is charged is what the map draws.

/** Distance of each tap upwind, in meters. */
export const TAP_METERS: readonly number[] = [
  15, 35, 60, 90, 125, 165, 215, 270,
];

/** The stretch of ground each tap stands for, in meters. */
export const TAP_SPACING: readonly number[] = [
  17.5, 22.5, 27.5, 32.5, 37.5, 45, 52.5, 42.5,
];

/** The length over which a tap's weight falls by e. */
export const DECAY_METERS = 100;

/** How far either side of straight upwind the plume widens, in degrees. */
export const FAN_DEGREES = 20;

/** Each tap's weight: exp(-d / decay) times its spacing in units of the decay length. */
export const TAP_WEIGHTS: readonly number[] = TAP_METERS.map(
  (meters, tap) =>
    (Math.exp(-meters / DECAY_METERS) * TAP_SPACING[tap]) / DECAY_METERS,
);

/** The share of a point's own pollen a full-strength wind carries away (about 0.876). */
export const CARRIED = TAP_WEIGHTS.reduce((sum, weight) => sum + weight, 0);
