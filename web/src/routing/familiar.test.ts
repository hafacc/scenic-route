import { expect, test } from "bun:test";
import { BOWED, STRAIGHT, walkGraph } from "../walks/walks.fixture";
import {
  decayedWeight,
  familiarByte,
  familiarField,
  familiarity,
  sighted,
  WALK_HALF_LIFE_MS,
  type WalkRecord,
} from "./familiar";
import { edgeDurableKey } from "./graph";

const NOW = Date.UTC(2026, 9, 14);

test("a weight halves every half-life and never grows by waiting", () => {
  const record = { weight: 4, at: NOW };
  expect(decayedWeight(record, NOW)).toBe(4);
  expect(decayedWeight(record, NOW + WALK_HALF_LIFE_MS)).toBeCloseTo(2, 12);
  expect(decayedWeight(record, NOW + 3 * WALK_HALF_LIFE_MS)).toBeCloseTo(
    0.5,
    12,
  );
  // A clock that ran backwards reads no time passed rather than inflating the count.
  expect(decayedWeight(record, NOW - WALK_HALF_LIFE_MS)).toBe(4);
});

test("a sighting decays what was there, then adds one", () => {
  const first = sighted(undefined, NOW);
  expect(first).toEqual({ weight: 1, at: NOW });
  const later = sighted(first, NOW + WALK_HALF_LIFE_MS);
  expect(later.weight).toBeCloseTo(1.5, 12);
  expect(later.at).toBe(NOW + WALK_HALF_LIFE_MS);
});

test("one pass reads full, half after a month, and its byte is capped like a baked attribute", () => {
  const pass = sighted(undefined, NOW);
  expect(familiarity(decayedWeight(pass, NOW))).toBe(1);
  expect(familiarity(decayedWeight(pass, NOW + WALK_HALF_LIFE_MS))).toBe(0.5);
  expect(familiarity(0)).toBe(0);
  expect(familiarity(1e9)).toBe(1);
  expect(familiarByte(1)).toBe(254);
  expect(familiarByte(1e9)).toBe(254);
  expect(familiarByte(0)).toBe(0);
});

test("the field lands each record on the edge with its durable key", () => {
  const graph = walkGraph();
  const records = new Map<number, WalkRecord>(
    BOWED.map((edge) => [edgeDurableKey(graph, edge), { weight: 1, at: NOW }]),
  );
  const field = familiarField(graph, records, NOW);
  for (const edge of BOWED) {
    expect(field?.edges[edge]).toBe(familiarByte(1));
  }
  for (const edge of STRAIGHT) {
    expect(field?.edges[edge]).toBe(0);
  }
  expect(field?.max).toBe(familiarByte(1) / 255);
});

test("no records, or only faded ones, build no field", () => {
  const graph = walkGraph();
  expect(familiarField(graph, new Map(), NOW)).toBeNull();
  const ghost = new Map([[edgeDurableKey(graph, 0), { weight: 0, at: NOW }]]);
  expect(familiarField(graph, ghost, NOW)).toBeNull();
});
