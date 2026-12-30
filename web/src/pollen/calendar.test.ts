import { expect, test } from "bun:test";
import { pollenRenderer } from "../tiles/pollen";
import {
  bloomState,
  dayOfYear,
  inFlower,
  type PollenSlot,
  type PollenTable,
  phase,
  pollenLevels,
  pollenTable,
  type Season,
  slotColors,
} from "./calendar";
import { UNNAMED_COLOR, UNNAMED_SLOT } from "./scale";

const SEASON: Season = [100, 120, 150];
const typical = (slot: PollenSlot): Season => slot.typical;

test("the state is 0 at the ends and outside, 1 at the peak", () => {
  expect(bloomState(SEASON, 90)).toBe(0);
  expect(bloomState(SEASON, 100)).toBe(0);
  expect(bloomState(SEASON, 110)).toBeCloseTo(0.5);
  expect(bloomState(SEASON, 120)).toBe(1);
  expect(bloomState(SEASON, 135)).toBeCloseTo(0.5);
  expect(bloomState(SEASON, 150)).toBe(0);
  expect(bloomState(SEASON, 200)).toBe(0);
});

test("the phase word follows the state and the side of the peak", () => {
  expect(phase(SEASON, 95)).toBeNull();
  expect(phase(SEASON, 104)).toBe("early");
  expect(phase(SEASON, 118)).toBe("peak");
  expect(phase(SEASON, 125)).toBe("peak");
  expect(phase(SEASON, 145)).toBe("ending");
  expect(phase(SEASON, 150)).toBeNull();
});

test("days of the year skip February 29", () => {
  expect(dayOfYear(new Date(2027, 0, 1))).toBe(1);
  expect(dayOfYear(new Date(2027, 4, 8))).toBe(128);
  expect(dayOfYear(new Date(2028, 2, 1))).toBe(60);
});

// Three slots: two in layer 0, one in layer 1, a slot 10 in layer 3.
const TABLE: PollenTable = {
  unnamedWeight: 0.5,
  slots: [
    {
      slot: 0,
      key: "Acer",
      common: "Maple",
      color: 2,
      count: 1,
      typical: [60, 80, 100],
      mix: 0.2,
    },
    {
      slot: 1,
      key: "Ulmus",
      common: "Elm",
      color: 8,
      count: 1,
      typical: [70, 90, 110],
      mix: 0.1,
    },
    {
      slot: 4,
      key: "Quercus",
      common: "Oak",
      color: 0,
      count: 1,
      typical: [95, 120, 140],
      mix: 0.4,
    },
    {
      slot: 10,
      key: "other",
      common: "Other wind-pollinated",
      color: 10,
      count: 1,
      typical: [200, 210, 220],
      mix: 0.3,
    },
  ],
};

test("a date with two tiles in flower asks for those two and the unnamed canopy's", () => {
  const { levels, layers } = pollenLevels(TABLE, typical, 98, new Set());
  expect(levels[0]).toBeGreaterThan(0);
  expect(levels[4]).toBeGreaterThan(0);
  expect(levels[10]).toBe(0);
  expect(levels[UNNAMED_SLOT]).toBeCloseTo(
    0.5 * (0.2 * levels[0] + 0.1 * levels[1] + 0.4 * levels[4]),
  );
  expect(layers).toEqual([0, 1, 3]);
});

test("a switched-off tree leaves the levels, the unnamed mix and its tile", () => {
  const { levels, states, layers } = pollenLevels(
    TABLE,
    typical,
    98,
    new Set(["Quercus", "unnamed"]),
  );
  expect(states[4]).toBeGreaterThan(0);
  expect(levels[4]).toBe(0);
  expect(levels[UNNAMED_SLOT]).toBe(0);
  expect(layers).toEqual([0]);
});

test("out of season nothing is asked for and the renderer fetches nothing", async () => {
  const { levels, layers } = pollenLevels(TABLE, typical, 300, new Set());
  expect(levels.every((level) => level === 0)).toBe(true);
  expect(layers).toEqual([]);
  const loaded = await pollenRenderer.load(
    {
      kind: "pollen",
      url: "http://unreachable.invalid/{layer}/{z}/{x}/{y}.webp",
      maxNativeZoom: 14,
      levels,
      colors: slotColors(TABLE),
      layers,
      wind: null,
    },
    { x: 0, y: 0, z: 14 },
  );
  expect(loaded).toBeNull();
});

test("each slot takes its manifest color, slot 11 the sage", () => {
  const colors = slotColors(TABLE);
  expect(colors[0]).toBe(2);
  expect(colors[4]).toBe(0);
  expect(colors[UNNAMED_SLOT]).toBe(UNNAMED_COLOR);
});

test("every city's manifest table is in flowering order with eleven slots", () => {
  for (const city of ["nyc", "sf", "stl", "phl"]) {
    const table = pollenTable(city);
    expect(table?.slots.map((slot) => slot.slot)).toEqual([
      0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10,
    ]);
  }
});

test("a day is in flower while any source is, switched off or not", () => {
  expect(inFlower(TABLE, typical, 98)).toBe(true);
  expect(inFlower(TABLE, typical, 210)).toBe(true);
  expect(inFlower(TABLE, typical, 300)).toBe(false);
});
