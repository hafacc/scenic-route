// The walked streets with their gaps at intersections closed, for drawing only: crossings carry no
// id of their own, so no walk is ever recorded on one. Nothing routed or remembered reads this.

import { edgeKind, type RoutingGraph } from "../routing/graph";

/** The most a gap may be, in meters: 98% or more of the ways over an intersection in each region. */
export const MAX_JOIN_METERS = 40;

/** A piece of sidewalk or path this short is a corner, not a block, so a gap may run over it. */
export const CORNER_METERS = 10;

// A gap already bridged by a way this much longer is left alone, or every diagonal would fill a square.
const DETOUR = 1.5;

interface Join {
  from: number;
  to: number;
  meters: number;
  edges: number[];
}

function otherEnd(graph: RoutingGraph, edge: number, node: number): number {
  return graph.edgeNodeA[edge] === node
    ? graph.edgeNodeB[edge]
    : graph.edgeNodeA[edge];
}

// Every way from `from` over edges `open` allows, nearest first, to each node `stop` ends one at.
function waysOut(
  graph: RoutingGraph,
  from: number,
  reach: number,
  open: (edge: number) => boolean,
  stop: (node: number) => boolean,
): Join[] {
  const meters = new Map<number, number>([[from, 0]]);
  const via = new Map<number, number>();
  const settled = new Set<number>();
  const ways: Join[] = [];
  for (;;) {
    let node = -1;
    let nearest = Number.POSITIVE_INFINITY;
    for (const [candidate, distance] of meters) {
      if (
        !settled.has(candidate) &&
        (distance < nearest || (distance === nearest && candidate < node))
      ) {
        node = candidate;
        nearest = distance;
      }
    }
    if (node < 0) {
      return ways;
    }
    settled.add(node);
    if (node !== from && stop(node)) {
      const edges: number[] = [];
      for (let at = node; at !== from; ) {
        const edge = via.get(at) as number;
        edges.push(edge);
        at = otherEnd(graph, edge, at);
      }
      ways.push({ from, to: node, meters: nearest, edges });
      continue;
    }
    for (let slot = graph.csr[node]; slot < graph.csr[node + 1]; slot++) {
      const edge = graph.adjacency[slot];
      const next = otherEnd(graph, edge, node);
      const distance = nearest + graph.edgeLength[edge];
      if (
        open(edge) &&
        distance <= reach &&
        distance < (meters.get(next) ?? Number.POSITIVE_INFINITY)
      ) {
        meters.set(next, distance);
        via.set(next, edge);
      }
    }
  }
}

/**
 * The strength of every edge to draw: `strengths` as walked, and the short unrecorded pieces
 * between two walked streets that meet at one intersection at the weaker of the two.
 *
 * A gap opens where a walked street stops, and closes at the walked streets nearest to it over
 * crossings, links and corners alone, so a block nobody walked, or a crossing with nothing walked
 * on its far side, is never drawn.
 */
export function joinWalks(
  graph: RoutingGraph,
  strengths: Uint8Array,
): Uint8Array {
  const joined = strengths.slice();
  const ends = new Uint8Array(graph.nodeCount);
  const strongest = new Uint8Array(graph.nodeCount);
  for (let edge = 0; edge < graph.edgeCount; edge++) {
    if (strengths[edge] > 0) {
      for (const node of [graph.edgeNodeA[edge], graph.edgeNodeB[edge]]) {
        ends[node] = Math.min(2, ends[node] + 1);
        strongest[node] = Math.max(strongest[node], strengths[edge]);
      }
    }
  }
  const short = (edge: number): boolean => {
    const kind = edgeKind(graph, edge);
    return (
      strengths[edge] === 0 &&
      (kind === "crossing" ||
        kind === "link" ||
        ((kind === "sidewalk" || kind === "path") &&
          graph.edgeLength[edge] <= CORNER_METERS))
    );
  };
  const joins: Join[] = [];
  for (let node = 0; node < graph.nodeCount; node++) {
    if (ends[node] === 1) {
      const ways = waysOut(
        graph,
        node,
        MAX_JOIN_METERS,
        short,
        (reached) => ends[reached] > 0,
      );
      for (const way of ways) {
        // Two loose ends find each other; one of the two is enough.
        if (ends[way.to] !== 1 || way.to > node) {
          joins.push(way);
        }
      }
    }
  }
  joins.sort(
    (one, other) =>
      one.meters - other.meters || one.from - other.from || one.to - other.to,
  );
  for (const { from, to, meters, edges } of joins) {
    const around = waysOut(
      graph,
      from,
      meters * DETOUR,
      (edge) => joined[edge] > 0,
      (reached) => reached === to,
    );
    if (around.length === 0) {
      const strength = Math.min(strongest[from], strongest[to]);
      for (const edge of edges) {
        joined[edge] = Math.max(joined[edge], strength);
      }
    }
  }
  return joined;
}
