import { expect, test } from "bun:test";
import { pollenLevels, pollenTable } from "../pollen/calendar";
import { DISPLAY_FULL, dequantize, fullScale } from "../pollen/scale";
import {
  edgeMultiplier,
  effSeconds,
  MAX_POLLEN_WEIGHT,
  minMultiplier,
} from "./cost";
import type { RoutingGraph } from "./graph";
import {
  compositePollen,
  decodePollenRow,
  PollenField,
  pollenTotal,
} from "./pollen";
import { buildGraph, KIND_RIDE, noPref, snapAtNode } from "./pollen.fixture";
import { findRoute, type RouteResult } from "./search";
import type { Snap } from "./snap";

// 0->1->3 the short "upper" way, 0->2->3 a longer "lower" one; stubs on each end.
function fork(): { graph: RoutingGraph; start: Snap; dest: Snap } {
  const graph = buildGraph(
    [
      { lat: 0, lng: 0 },
      { lat: 0.0005, lng: 0.0015 },
      { lat: -0.001, lng: 0.0015 },
      { lat: 0, lng: 0.003 },
      { lat: 0, lng: -0.0005 },
      { lat: 0, lng: 0.0035 },
    ],
    [
      { a: 4, b: 0 },
      { a: 0, b: 1 },
      { a: 1, b: 3 },
      { a: 0, b: 2 },
      { a: 2, b: 3 },
      { a: 3, b: 5 },
    ],
  );
  return {
    graph,
    start: snapAtNode(graph, 0, 0),
    dest: snapAtNode(graph, 3, 5),
  };
}

const UPPER = [1, 2];
const upperTaken = (result: RouteResult | null): boolean =>
  (result?.steps ?? []).some((step) => UPPER.includes(step.edge));

// Two slots: slot 0 heavy on the upper way, slot 4 light everywhere.
const ROWS = new Map<number, Uint8Array>([
  [0, Uint8Array.from([0, 220, 220, 0, 0, 0])],
  [4, Uint8Array.from([40, 40, 40, 40, 40, 40])],
]);

function levelsWith(slot0: number, slot4: number): number[] {
  const levels = Array.from({ length: 12 }, () => 0);
  levels[0] = slot0;
  levels[4] = slot4;
  return levels;
}

test("the weight turns a fork away from the pollen edges, and 0 changes nothing", () => {
  const { graph, start, dest } = fork();
  const before = findRoute(graph, start, dest, noPref({ pollen: 0 }));
  graph.pollen = compositePollen(ROWS, levelsWith(1, 1), graph.edgeCount);
  expect(upperTaken(before)).toBe(true);
  expect(upperTaken(findRoute(graph, start, dest, noPref()))).toBe(true);
  const avoided = findRoute(
    graph,
    start,
    dest,
    noPref({ pollen: MAX_POLLEN_WEIGHT }),
  );
  expect(upperTaken(avoided)).toBe(false);
});

test("the chip share falls when the route walks round the pollen", () => {
  const { graph, start, dest } = fork();
  graph.pollen = compositePollen(ROWS, levelsWith(1, 1), graph.edgeCount);
  const plain = findRoute(graph, start, dest, noPref());
  const avoided = findRoute(
    graph,
    start,
    dest,
    noPref({ pollen: MAX_POLLEN_WEIGHT }),
  );
  expect(avoided?.factors.pollen).toBeLessThan(plain?.factors.pollen ?? 0);
});

test("a switched-off tree removes its charge, and out of season the multiplier is 1", () => {
  const { graph, start, dest } = fork();
  graph.pollen = compositePollen(ROWS, levelsWith(0, 1), graph.edgeCount);
  const weights = noPref({ pollen: MAX_POLLEN_WEIGHT });
  expect(upperTaken(findRoute(graph, start, dest, weights))).toBe(true);
  graph.pollen = compositePollen(ROWS, levelsWith(0, 0), graph.edgeCount);
  for (let edge = 0; edge < graph.edgeCount; edge++) {
    expect(edgeMultiplier(graph, edge, weights)).toBe(1);
  }
});

test("the weight never lowers the A* floor", () => {
  const { graph } = fork();
  graph.pollen = compositePollen(ROWS, levelsWith(1, 1), graph.edgeCount);
  expect(minMultiplier(graph, noPref({ pollen: MAX_POLLEN_WEIGHT }))).toBe(
    minMultiplier(graph, noPref()),
  );
});

test("a ride is never charged, even with a row byte under it", () => {
  const graph = buildGraph(
    [
      { lat: 0, lng: 0 },
      { lat: 0, lng: 0.01 },
    ],
    [{ a: 0, b: 1, kind: KIND_RIDE, duration: 120 }],
  );
  const plain = effSeconds(graph, 0, noPref(), 0, 0);
  graph.pollen = new PollenField(Uint8Array.from([255]));
  expect(
    effSeconds(graph, 0, noPref({ pollen: MAX_POLLEN_WEIGHT }), 0, 0),
  ).toBe(plain);
});

test("an edge's charge is the map's formula on the same inputs", () => {
  const table = pollenTable("nyc");
  expect(table).not.toBeNull();
  if (table === null) {
    return;
  }
  // Mid-May in New York: oaks, planes and the unnamed canopy are all in.
  const { levels } = pollenLevels(
    table,
    (slot) => slot.typical,
    130,
    new Set(),
  );
  const bytes = new Map<number, number>([
    [0, 90],
    [4, 200],
    [7, 30],
    [11, 160],
  ]);
  const rows = new Map(
    [...bytes].map(([slot, byte]) => [slot, Uint8Array.from([byte])]),
  );
  let mapTotal = 0;
  for (const [slot, byte] of bytes) {
    mapTotal += dequantize(byte, fullScale(slot)) * levels[slot];
  }
  expect(pollenTotal(bytes, levels)).toBeCloseTo(mapTotal, 12);
  const field = compositePollen(rows, levels, 1);
  expect(field.attrAt(0, 0)).toBeCloseTo(
    Math.min(1, mapTotal / DISPLAY_FULL),
    2,
  );
});

test("a row for another graph is refused", () => {
  const bytes = new Uint8Array(12 + 3);
  bytes.set([0x50, 0x4c, 0x4e, 0x45]);
  const view = new DataView(bytes.buffer);
  view.setUint16(4, 1, true);
  bytes[6] = 4;
  bytes[7] = 1;
  view.setUint32(8, 3, true);
  expect(decodePollenRow(bytes.buffer, 4, 3).length).toBe(3);
  expect(() => decodePollenRow(bytes.buffer, 4, 4)).toThrow(/3 edges/);
  expect(() => decodePollenRow(bytes.buffer, 5, 3)).toThrow(/slot 4/);
});
