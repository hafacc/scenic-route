// Two ways between the same corners, close to even, so a walk history can tip which one wins.

import { decodeFixture } from "../routing/core.fixture";
import { buildGraph, snapAtNode } from "../routing/ferry.fixture";
import { NO_SOURCE_ID, type RoutingGraph } from "../routing/graph";
import { encodeGraph } from "../routing/graph-bytes.fixture";
import type { Snap } from "../routing/snap";

// Near the equator, where the snap index's reference latitude is exact.
export const NODES = [
  { lat: 0.001, lng: 0.001 }, // 0: start
  { lat: 0.001, lng: 0.003 }, // 1: the straight way's midpoint
  { lat: 0.0013, lng: 0.003 }, // 2: the bowed way's midpoint, 33 m north
  { lat: 0.001, lng: 0.005 }, // 3: destination
];

// Edges 0 and 1 are the straight way, 2 and 3 the bowed one, about 2% longer.
export const STRAIGHT = [0, 1];
export const BOWED = [2, 3];

function zigzag(value: number, into: number[]): void {
  let encoded = value < 0 ? -2 * value - 1 : 2 * value;
  while (encoded >= 0x80) {
    into.push((encoded & 0x7f) | 0x80);
    encoded = Math.floor(encoded / 0x80);
  }
  into.push(encoded);
}

// Straight-line geometry and a source id per edge, which `buildGraph` leaves out.
export function straightGraph(
  nodes: readonly { lat: number; lng: number }[],
  pairs: readonly (readonly [number, number])[],
): RoutingGraph {
  const graph = buildGraph(
    [...nodes],
    pairs.map(([a, b]) => ({
      a,
      b,
      ferry: false,
      cover: 0,
      durationSeconds: 0,
    })),
  );
  const bytes: number[] = [];
  for (let edge = 0; edge < graph.edgeCount; edge++) {
    const a = graph.edgeNodeA[edge];
    const b = graph.edgeNodeB[edge];
    graph.edgeGeomOffset[edge] = bytes.length;
    graph.edgeGeomCount[edge] = 2;
    zigzag(graph.nodeQx[a], bytes);
    zigzag(graph.nodeQy[a], bytes);
    zigzag(graph.nodeQx[b] - graph.nodeQx[a], bytes);
    zigzag(graph.nodeQy[b] - graph.nodeQy[a], bytes);
  }
  graph.geometry = Uint8Array.from(bytes);
  graph.edgeSourceId = Uint32Array.from(
    { length: graph.edgeCount },
    (_, edge) => 1000 + edge,
  );
  graph.edgeOrdinal = new Uint8Array(graph.edgeCount);
  graph.nodeComponent = new Uint16Array(graph.nodeCount);
  return graph;
}

export function walkGraph(): RoutingGraph {
  return straightGraph(NODES, [
    [0, 1],
    [1, 3],
    [0, 2],
    [2, 3],
  ]);
}

/** `walkGraph` as a graph file the Rust core routes on, edge for edge. */
export function walkGraphFile(): RoutingGraph {
  const graph = walkGraph();
  return decodeFixture(
    encodeGraph({
      originLng: graph.originLng,
      originLat: graph.originLat,
      scale: graph.scale,
      nodes: Array.from(graph.nodeQx, (qx, node) => ({
        qx,
        qy: graph.nodeQy[node],
      })),
      edges: Array.from(graph.edgeNodeA, (a, edge) => ({
        a,
        b: graph.edgeNodeB[edge],
        kind: 0,
        length: graph.edgeLength[edge],
        sourceId: graph.edgeSourceId[edge],
      })),
    }),
  );
}

// An avenue running north, crossed by a street, met by a dead-end side street, with a short block and a stub.
export const GRID_NODES = [
  { lat: 0.001, lng: 0.002 }, // 0: avenue, south end
  { lat: 0.002, lng: 0.002 }, // 1: avenue at the cross street
  { lat: 0.003, lng: 0.002 }, // 2: avenue at the side street
  { lat: 0.004, lng: 0.002 }, // 3: avenue, north end
  { lat: 0.002, lng: 0.001 }, // 4: cross street, west end
  { lat: 0.002, lng: 0.003 }, // 5: cross street at the stub
  { lat: 0.002, lng: 0.0033 }, // 6: the short block's east corner, 33 m on
  { lat: 0.002, lng: 0.0043 }, // 7: cross street, east end
  { lat: 0.003, lng: 0.001 }, // 8: side street, west end
  { lat: 0.002108, lng: 0.003 }, // 9: the stub's end, 12 m north
];

// Every edge but the short block and the stub is 111 m.
export const AVENUE = [0, 1, 2];
export const CROSS_WEST = 3;
export const CROSS_EAST = 4;
export const SHORT_BLOCK = 5;
export const CROSS_FAR = 6;
export const SIDE_STREET = 7;
export const STUB = 8;

export function gridGraph(): RoutingGraph {
  return straightGraph(GRID_NODES, [
    [0, 1],
    [1, 2],
    [2, 3],
    [4, 1],
    [1, 5],
    [5, 6],
    [6, 7],
    [8, 2],
    [5, 9],
  ]);
}

export function ends(graph: RoutingGraph): { start: Snap; dest: Snap } {
  return { start: snapAtNode(graph, 0, 0), dest: snapAtNode(graph, 3, 1) };
}

const CORNER_METERS_PER_DEGREE = 111_195;

// Two streets crossing at an intersection with a sidewalk either side of each: a crossing over each
// arm, a corner of 5 m, and a street on past the next intersection. In meters east and north.
const CORNER_SPOTS: readonly (readonly [number, number])[] = [
  [0, 0], // 0: the north sidewalk, west end
  [100, 0], // 1: the corner before the avenue
  [115, 0], // 2: the corner past it
  [215, 0], // 3: the end of the next block
  [230, 0], // 4: past the next avenue
  [330, 0], // 5: the end of the block after
  [115, 5], // 6: round the corner, on the avenue's sidewalk
  [115, 105], // 7: the avenue's sidewalk, north end
  [100, -20], // 8: the corner over the street
  [0, -20], // 9: the south sidewalk, west end
  [115, -20], // 10: the south corner past the avenue
  [215, -20], // 11: the south sidewalk, east end
];

/** The edges of `cornerGraph`. */
export const CORNER = {
  west: 0,
  overAvenue: 1,
  middle: 2,
  overNext: 3,
  east: 4,
  corner: 5,
  north: 6,
  overStreet: 7,
  southWest: 8,
  overSouth: 9,
  overStreetEast: 10,
  southEast: 11,
} as const;

/** A crossroads whose crossings have no id, as the built graphs' don't. */
export function cornerGraph(): RoutingGraph {
  const graph = straightGraph(
    CORNER_SPOTS.map(([east, north]) => ({
      lat: 0.002 + north / CORNER_METERS_PER_DEGREE,
      lng: 0.001 + east / CORNER_METERS_PER_DEGREE,
    })),
    [
      [0, 1],
      [1, 2],
      [2, 3],
      [3, 4],
      [4, 5],
      [2, 6],
      [6, 7],
      [1, 8],
      [9, 8],
      [8, 10],
      [2, 10],
      [10, 11],
    ],
  );
  for (const edge of [
    CORNER.overAvenue,
    CORNER.overNext,
    CORNER.overStreet,
    CORNER.overSouth,
    CORNER.overStreetEast,
  ]) {
    graph.edgeKindSide[edge] = 1;
    graph.edgeSourceId[edge] = NO_SOURCE_ID;
  }
  return graph;
}

/** Walks over `cornerGraph` as [edge, strength], for the drawn joins. */
export const JOIN_CASES: readonly {
  name: string;
  walked: readonly (readonly [number, number])[];
}[] = [
  {
    name: "a street walked on over an avenue is joined at the weaker strength",
    walked: [
      [CORNER.west, 200],
      [CORNER.middle, 90],
    ],
  },
  {
    name: "a turn at the corner is joined over the crossing and the corner",
    walked: [
      [CORNER.west, 200],
      [CORNER.north, 200],
    ],
  },
  {
    name: "a block nobody walked is not filled",
    walked: [
      [CORNER.west, 200],
      [CORNER.east, 200],
    ],
  },
  {
    name: "a walk along one side draws no crossing to the other",
    walked: [[CORNER.west, 200]],
  },
  {
    name: "a walk past a side street draws only its own crossing",
    walked: [
      [CORNER.west, 200],
      [CORNER.middle, 200],
      [CORNER.southEast, 120],
    ],
  },
];
