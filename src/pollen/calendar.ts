// Which pollen slots are in flower on a day, and how strongly each counts on the map and route.

import manifest from "../tree-cover/manifest.json";
import {
  LAYERS,
  SLOTS,
  SLOTS_PER_TILE,
  UNNAMED_COLOR,
  UNNAMED_KEY,
  UNNAMED_SLOT,
} from "./scale";

// [start, peak, end] as non-leap days of the year.
export type Season = readonly [number, number, number];

// One manifest slot, 0..10.
export interface PollenSlot {
  slot: number;
  key: string;
  common: string;
  color: number;
  count: number;
  typical: [number, number, number];
  mix: number;
}

// A city's pollen table from the manifest.
export interface PollenTable {
  slots: readonly PollenSlot[];
  unnamedWeight: number;
}

// A flowering phase's word: "peak" at a state of 0.7 or more.
export type Phase = "early" | "peak" | "ending";

const PEAK_STATE = 0.7;
const DAYS_BEFORE_MONTH = [
  0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334,
];

// The city's pollen table, or null for a city without one.
export function pollenTable(cityId: string): PollenTable | null {
  const city = manifest.cities.find((entry) => entry.id === cityId);
  const pollen = (city?.field as { pollen?: PollenTable } | undefined)?.pollen;
  return pollen ?? null;
}

// A local date as a non-leap day of the year, January 1 = 1; February 29 reads as March 1.
export function dayOfYear(date: Date): number {
  return DAYS_BEFORE_MONTH[date.getMonth()] + date.getDate();
}

// 0..1: a raised cosine from start up to peak and down to end, 0 outside.
export function bloomState([start, peak, end]: Season, day: number): number {
  if (day <= start || day >= end) {
    return 0;
  } else if (day <= peak) {
    return 0.5 - 0.5 * Math.cos((Math.PI * (day - start)) / (peak - start));
  } else {
    return 0.5 + 0.5 * Math.cos((Math.PI * (day - peak)) / (end - peak));
  }
}

// The legend's word for a slot on a day, or null when it is not in flower.
export function phase(season: Season, day: number): Phase | null {
  const state = bloomState(season, day);
  if (state <= 0) {
    return null;
  } else if (state >= PEAK_STATE) {
    return "peak";
  } else {
    return day < season[1] ? "early" : "ending";
  }
}

// What each slot counts for on a day with some trees switched off.
export interface PollenLevels {
  states: number[]; // per slot 0..10, the flowering state
  levels: number[]; // per slot 0..11: state × on, and slot 11's weighted city-average mix
  layers: number[]; // the packed tiles holding a nonzero level
}

// Each slot's level on `day`, given each key's season and the switched-off keys.
export function pollenLevels(
  table: PollenTable,
  seasonOf: (slot: PollenSlot) => Season,
  day: number,
  off: ReadonlySet<string>,
): PollenLevels {
  const states = Array.from({ length: SLOTS - 1 }, () => 0);
  const levels = Array.from({ length: SLOTS }, () => 0);
  let unnamed = 0;
  for (const slot of table.slots) {
    const state = bloomState(seasonOf(slot), day);
    states[slot.slot] = state;
    const level = off.has(slot.key) ? 0 : state;
    levels[slot.slot] = level;
    unnamed += slot.mix * level;
  }
  levels[UNNAMED_SLOT] = off.has(UNNAMED_KEY)
    ? 0
    : table.unnamedWeight * unnamed;
  const layers = Array.from({ length: LAYERS }, (_, layer) => layer).filter(
    (layer) =>
      levels
        .slice(layer * SLOTS_PER_TILE, (layer + 1) * SLOTS_PER_TILE)
        .some((level) => level > 0),
  );
  return { states, levels, layers };
}

// Each slot's genus palette index, slot 11 the unnamed canopy's sage.
export function slotColors(table: PollenTable): number[] {
  const colors = Array.from({ length: SLOTS }, () => UNNAMED_COLOR);
  for (const slot of table.slots) {
    colors[slot.slot] = slot.color;
  }
  return colors;
}

/** Whether any pollen source flowers on `day`, whatever the legend has switched off. */
export function inFlower(
  table: PollenTable,
  seasonOf: (slot: PollenSlot) => Season,
  day: number,
): boolean {
  return table.slots.some((slot) => bloomState(seasonOf(slot), day) > 0);
}
