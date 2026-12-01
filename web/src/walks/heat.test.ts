import { expect, test } from "bun:test";
import { DEFAULT_CITY } from "../cities";
import { lensExtrasForCity } from "../lenses/lenses";
import { offeredOverlays } from "../overlays/registry";
import { familiarByte, familiarField } from "../routing/familiar";
import { edgeDurableKey } from "../routing/graph";
import { projectX, projectY } from "../tiles/mercator";
import { HEAT_LINE_VALUES, heatLines } from "./heat";
import { HEAT_TILE_SIZE, heatAlpha, heatRadius } from "./heat-raster";
import { BOWED, NODES, walkGraph } from "./walks.fixture";

const NOW = Date.UTC(2026, 9, 14);

function walked(weight: number) {
  const graph = walkGraph();
  const records = new Map(
    BOWED.map((edge) => [edgeDurableKey(graph, edge), { weight, at: NOW }]),
  );
  const field = familiarField(graph, records, NOW);
  if (!field) {
    throw new Error("no field");
  }
  return { graph, field };
}

// The tile holding a node at `z`, and the pixel the node falls on inside it.
function tileOf(node: number, z: number) {
  const px = projectX(NODES[node].lng, z);
  const py = projectY(NODES[node].lat, z);
  const x = Math.floor(px / HEAT_TILE_SIZE);
  const y = Math.floor(py / HEAT_TILE_SIZE);
  return {
    x,
    y,
    column: Math.floor(px - x * HEAT_TILE_SIZE),
    row: Math.floor(py - y * HEAT_TILE_SIZE),
  };
}

test("lines run only along walked edges, at their familiarity", () => {
  const { graph, field } = walked(0.5);
  const lines = heatLines(graph, field);
  expect(lines.length).toBe(BOWED.length * HEAT_LINE_VALUES);
  for (const [index, edge] of BOWED.entries()) {
    const a = NODES[graph.edgeNodeA[edge]];
    const b = NODES[graph.edgeNodeB[edge]];
    const [x0, y0, x1, y1, familiarity] = lines.slice(index * HEAT_LINE_VALUES);
    expect(x0).toBeCloseTo(projectX(a.lng, 0), 6);
    expect(y0).toBeCloseTo(projectY(a.lat, 0), 6);
    expect(x1).toBeCloseTo(projectX(b.lng, 0), 6);
    expect(y1).toBeCloseTo(projectY(b.lat, 0), 6);
    expect(familiarity).toBe(familiarByte(0.5) / 255);
  }
});

test("a walked street is as strong at every zoom, and nothing away from it", () => {
  const { graph, field } = walked(1);
  const lines = heatLines(graph, field);
  const strengths: number[] = [];
  for (const z of [11, 13, 14, 16, 18]) {
    // Node 2 is the bowed way's midpoint, which the walk passed through.
    const { x, y, column, row } = tileOf(2, z);
    const alpha = heatAlpha(lines, z, x, y);
    strengths.push(alpha[row * HEAT_TILE_SIZE + column]);
    // The far corner of the tile is nowhere near the street.
    const far = (column + 128) % HEAT_TILE_SIZE;
    const away = (row + 128) % HEAT_TILE_SIZE;
    expect(alpha[away * HEAT_TILE_SIZE + far]).toBe(0);
  }
  for (const strength of strengths) {
    expect(strength).toBeGreaterThan(190);
    expect(strength).toBeLessThan(215);
  }
});

test("the glow widens with the zoom, more slowly than the street", () => {
  expect(heatRadius(11)).toBe(heatRadius(13));
  for (let z = 13; z < 20; z++) {
    expect(heatRadius(z + 1)).toBeGreaterThan(heatRadius(z));
    expect(heatRadius(z + 1)).toBeLessThan(2 * heatRadius(z));
  }
});

test("a street cut in two, or crossed by another, is no darker there", () => {
  const z = 13;
  const at = (x: number, y: number) => [x / 2 ** z, y / 2 ** z];
  const whole = [...at(0, 100), ...at(200, 100), 1];
  const cut = [
    ...[...at(0, 100), ...at(100, 100), 1],
    ...[...at(100, 100), ...at(200, 100), 1],
  ];
  const crossed = [...whole, ...[...at(100, 0), ...at(100, 200), 1]];
  const strength = (lines: number[]): number =>
    heatAlpha(Float64Array.from(lines), z, 0, 0)[100 * HEAT_TILE_SIZE + 100];
  expect(strength(cut)).toBe(strength(whole));
  expect(strength(crossed)).toBeLessThanOrEqual(213);
  expect(strength(crossed)).toBeGreaterThanOrEqual(strength(whole));
});

test("a newer walk reads hotter, and no walks draw nothing", () => {
  const old = walked(0.3);
  const recent = walked(1);
  const { x, y, column, row } = tileOf(2, 13);
  const at = row * HEAT_TILE_SIZE + column;
  const faint = heatAlpha(heatLines(old.graph, old.field), 13, x, y)[at];
  const strong = heatAlpha(heatLines(recent.graph, recent.field), 13, x, y)[at];
  expect(strong).toBeGreaterThan(faint);
  expect(heatAlpha(new Float64Array(0), 13, x, y).every((v) => v === 0)).toBe(
    true,
  );
});

test("the walks layer is offered only where the shell has found walks", () => {
  expect(offeredOverlays(DEFAULT_CITY, false)).not.toContain("walks");
  expect(offeredOverlays(DEFAULT_CITY, true)).toContain("walks");
  expect(lensExtrasForCity(DEFAULT_CITY, true)).toContain("walks");
  expect(lensExtrasForCity(DEFAULT_CITY, false)).not.toContain("walks");
});
