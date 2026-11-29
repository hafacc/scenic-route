// A small walking graph for pollen routing tests, every field the router reads filled in.

import type { RouteWeights } from "./cost";
import { NO_GEOMETRY, type RoutingGraph } from "./graph";
import { haversineMeters, type Snap } from "./snap";

export const SCALE = 1e-6;
export const KIND_SIDEWALK = 0;
export const KIND_RIDE = 7;

/** Weights with nothing priced but what `over` sets. */
export const noPref = (over: Partial<RouteWeights> = {}): RouteWeights => ({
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

/** A node at a position. */
export interface NodeSpec {
  lat: number;
  lng: number;
}

/** An edge between two nodes. */
export interface EdgeSpec {
  a: number;
  b: number;
  kind?: number;
  duration?: number;
  flags?: number;
}

/** The graph of the nodes and edges, with no fields. */
export function buildGraph(nodes: NodeSpec[], edges: EdgeSpec[]): RoutingGraph {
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
    edgeFlags: Uint8Array.from(edges, (edge) => edge.flags ?? 0),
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

/** A snap at a node, on one of its edges. */
export function snapAtNode(
  graph: RoutingGraph,
  node: number,
  walkEdge: number,
): Snap {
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
