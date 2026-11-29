// The pollen field's scales, one set for the map and the router so the two charge alike.

// A tile byte's full scale for slots 0..10, emission units per m²; must equal FULL_DENSITY in
// crates/tiler/src/pollen_field.rs.
export const FULL_DENSITY = 1.0;
// Slot 11's full scale, a cover fraction; FULL_COVER in the same file.
export const FULL_COVER = 1.0;
// The summed level the map draws at full strength and the router charges in full; fixed all
// season and shared by every city, so a quiet day looks quiet and cities compare.
export const DISPLAY_FULL = 0.5;

// Slots 0..9 named genera, 10 "other wind-pollinated", 11 unnamed canopy.
export const SLOTS = 12;
export const OTHER_SLOT = 10;
export const UNNAMED_SLOT = 11;
// Three slots per packed tile (RGB), four tiles per position.
export const SLOTS_PER_TILE = 3;
export const LAYERS = SLOTS / SLOTS_PER_TILE;
// The genus wash's palette index slot 11 always takes: the sage of canopy no inventory names.
export const UNNAMED_COLOR = 11;
// The toggle keys of slots 10 and 11.
export const OTHER_KEY = "other";
export const UNNAMED_KEY = "unnamed";

// A tile byte back to the value it stands for.
export function dequantize(byte: number, full: number): number {
  const root = byte / 255;
  return root * root * full;
}

// A slot's full scale.
export function fullScale(slot: number): number {
  return slot === UNNAMED_SLOT ? FULL_COVER : FULL_DENSITY;
}

// How strongly a summed level is drawn, 0..1.
export function strength(total: number): number {
  return Math.min(1, total / DISPLAY_FULL) ** 0.5;
}
