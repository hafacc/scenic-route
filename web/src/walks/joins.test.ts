import { expect, test } from "bun:test";
import { familiarField } from "../routing/familiar";
import { edgeDurableKey } from "../routing/graph";
import { heatLines } from "./heat";
import { joinWalks } from "./joins";
import { CORNER, cornerGraph, JOIN_CASES } from "./walks.fixture";

// The edges each case draws beyond those walked, by the case's place in the list.
const FILLED: readonly Readonly<Record<number, number>>[] = [
  { [CORNER.overAvenue]: 90 },
  { [CORNER.overAvenue]: 200, [CORNER.corner]: 200 },
  {},
  {},
  { [CORNER.overAvenue]: 200, [CORNER.overStreetEast]: 120 },
];

for (const [index, { name, walked }] of JOIN_CASES.entries()) {
  test(name, () => {
    const graph = cornerGraph();
    const strengths = new Uint8Array(graph.edgeCount);
    for (const [edge, strength] of walked) {
      strengths[edge] = strength;
    }
    const expected = strengths.slice();
    for (const [edge, strength] of Object.entries(FILLED[index])) {
      expected[Number(edge)] = strength;
    }
    expect(joinWalks(graph, strengths)).toEqual(expected);
  });
}

test("the familiarity a route is scored on is left as walked", () => {
  const graph = cornerGraph();
  const now = Date.UTC(2026, 9, 14);
  const records = new Map(
    [CORNER.west, CORNER.middle].map((edge) => [
      edgeDurableKey(graph, edge),
      { weight: 1, at: now },
    ]),
  );
  const field = familiarField(graph, records, now);
  if (!field) {
    throw new Error("no field");
  }
  const before = field.edges.slice();
  heatLines(graph, field);
  expect(field.edges).toEqual(before);
  expect(field.edges[CORNER.overAvenue]).toBe(0);
});
