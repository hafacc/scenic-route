import { expect, test } from "bun:test";
import { pollenLevels, pollenTable } from "../pollen/calendar";
import { DISPLAY_FULL, dequantize, fullScale } from "../pollen/scale";
import {
  edgeMultiplier,
  effSeconds,
  MAX_POLLEN_WEIGHT,
  minMultiplier,
  type RouteWeights,
} from "./cost";
import { NO_GEOMETRY, type RoutingGraph } from "./graph";
import {
  compositePollen,
  decodePollenRow,
  PollenField,
  pollenTotal,
} from "./pollen";
import { findRoute, type RouteResult } from "./search";
import { haversineMeters, type Snap } from "./snap";

const SCALE = 1e-6;
const KIND_SIDEWALK = 0;
const KIND_RIDE = 7;

const noPref = (over: Partial<RouteWeights> = {}): RouteWeights => ({
  tree: 0,
  ferry: 0,
  landmark: 0,
  art: 0,
  highway: 0,
  hill: 0,
  commercial: 0,
  industrial: 0,
  pollen: 0,
  historic: 0,
  bridge: 0,
  shade: 0,
  shelter: 0,
  familiar: 0,
  transit: 0,
  allowFerries: false,
  allowSheds: true,
  allowTransit: true,
  allowCrossings: true,
  ...over,
});

interface NodeSpec {
  lat: number;
  lng: number;
}

interface EdgeSpec {
  a: number;
  b: number;
  kind?: number;
  duration?: number;
}

function buildGraph(nodes: NodeSpec[], edges: EdgeSpec[]): RoutingGraph {
  const nodeCount = nodes.length;
  const edgeCount = edges.length;
  const nodeQx = Int32Array.from(nodes, (node) => Math.round(node.lng / SCALE));
  const nodeQy = Int32Array.from(nodes, (node) => Math.round(node.lat / SCALE));
  const edgeNodeA = Uint32Array.from(edges, (edge) => edge.a);
  const edgeNodeB = Uint32Array.from(edges, (edge) => edge.b);
  const edgeLength = Float32Array.from(edges, (edge) =>
    haversineMeters(
      nodeQy[edge.a] * SCALE,
      nodeQx[edge.a] * SCALE,
      nodeQy[edge.b] * SCALE,
      nodeQx[edge.b] * SCALE,
    ),
  );
  const edgeKindSide = Uint8Array.from(
    edges,
    (edge) => edge.kind ?? KIND_SIDEWALK,
  );
  const edgeDurationSeconds = Uint16Array.from(
    edges,
    (edge) => edge.duration ?? 0,
  );
  const adjacency: number[][] = Array.from({ length: nodeCount }, () => []);
  edges.forEach((edge, index) => {
    adjacency[edge.a].push(index);
    adjacency[edge.b].push(index);
  });
  const csr = new Uint32Array(nodeCount + 1);
  const flat = new Uint32Array(2 * edgeCount);
  let cursor = 0;
  for (let node = 0; node < nodeCount; node++) {
    csr[node] = cursor;
    for (const edge of adjacency[node]) {
      flat[cursor++] = edge;
    }
  }
  csr[nodeCount] = cursor;
  const zeros = (): Uint8Array => new Uint8Array(edgeCount);
  return {
    nodeCount,
    edgeCount,
    originLng: 0,
    originLat: 0,
    scale: SCALE,
    nodeQx,
    nodeQy,
    csr,
    adjacency: flat,
    edgeNodeA,
    edgeNodeB,
    edgeLength,
    edgeGeomOffset: new Uint32Array(edgeCount).fill(NO_GEOMETRY),
    edgeGeomCount: new Uint16Array(edgeCount),
    edgeCover: zeros(),
    edgeNameId: new Uint16Array(edgeCount).fill(0xffff),
    edgeKindSide,
    edgeFlags: zeros(),
    maxCover: 0,
    edgeLandmark: zeros(),
    edgeArt: zeros(),
    edgeHighway: zeros(),
    edgeAscent: zeros(),
    edgeDescent: zeros(),
    maxRelief: 0,
    edgeCommercial: zeros(),
    edgeIndustrial: zeros(),
    edgeHistoric: zeros(),
    edgeBridge: zeros(),
    edgeDirectCanopy: zeros(),
    nodePlatform: new Uint8Array(nodeCount),
    nodeMidRoadway: new Uint8Array(nodeCount),
    maxLandmark: 0,
    maxArt: 0,
    maxCommercial: 0,
    maxIndustrial: 0,
    maxHistoric: 0,
    maxBridge: 0,
    shade: null,
    sheds: null,
    ferries: null,
    transit: null,
    familiar: null,
    pollen: null,
    edgeDurationSeconds,
    ferryEdges: new Uint32Array(0),
    boardEdges: new Uint32Array(0),
    transitEdges: new Uint32Array(0),
    names: [],
    geometry: new Uint8Array(0),
  } as unknown as RoutingGraph;
}

function snapAtNode(graph: RoutingGraph, node: number, walkEdge: number): Snap {
  const atA = graph.edgeNodeA[walkEdge] === node;
  return {
    edge: walkEdge,
    metersFromA: atA ? 0 : graph.edgeLength[walkEdge],
    point: {
      lat: graph.nodeQy[node] * graph.scale,
      lng: graph.nodeQx[node] * graph.scale,
    },
    distanceMeters: 0,
    component: 0,
  };
}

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
