// A four-node city for the worker's tests: two ways from start to dest, the second leafy, encoded
// as a real graph file so the core decodes it as it does a city's.

import { startCore } from "../../scripts/core-wasm";
import { cityById } from "../cities";
import { CoreCity, localClock, type ReadFile } from "./core";
import type { RouteWeights } from "./cost";
import type { FamiliarField } from "./familiar";
import { weights } from "./ferry.fixture";
import { decodeGraph, type RoutingGraph } from "./graph";
import { encodeGraph, NAME_NONE } from "./graph-bytes.fixture";
import type { RouteResult } from "./search";
import { haversineMeters, type Snap } from "./snap";

await startCore();

export const CITY = "nyc";
export const CLOCK = { tick: 0, dateMs: Date.UTC(2026, 5, 21, 16, 0, 0) };
export const PLAN_WEIGHTS = weights(1, 0, false);
export { weights };

const SCALE = 1e-6;
// start, middle (bare), detour (leafy), dest
const NODES: readonly [number, number][] = [
  [-73.99, 40.75],
  [-73.98, 40.75],
  [-73.985, 40.76],
  [-73.97, 40.75],
];
const EDGES: readonly [number, number, number][] = [
  [0, 1, 13],
  [1, 3, 13],
  [0, 2, 242],
  [2, 3, 242],
];

/** The city's graph file. */
export function graphBytes(): ArrayBuffer {
  return encodeGraph({
    originLng: 0,
    originLat: 0,
    scale: SCALE,
    nodes: NODES.map(([lng, lat]) => ({
      qx: Math.round(lng / SCALE),
      qy: Math.round(lat / SCALE),
    })),
    edges: EDGES.map(([from, to, cover]) => ({
      a: from,
      b: to,
      kind: 0,
      length: haversineMeters(
        NODES[from][1],
        NODES[from][0],
        NODES[to][1],
        NODES[to][0],
      ),
      nameId: NAME_NONE,
      cover,
    })),
  });
}

export const graph: RoutingGraph = decodeGraph(graphBytes(), {
  hash: "",
  keyHash: "",
});

/** A snap onto `edge` at its end `node`. */
export function snapAtNode(node: number, edge: number): Snap {
  const atA = graph.edgeNodeA[edge] === node;
  return {
    edge,
    metersFromA: atA ? 0 : graph.edgeLength[edge],
    point: {
      lat: graph.originLat + graph.nodeQy[node] * graph.scale,
      lng: graph.originLng + graph.nodeQx[node] * graph.scale,
    },
    distanceMeters: 0,
    component: 0,
  };
}

export const start = snapAtNode(0, 0);
export const dest = snapAtNode(3, 1);

export const NYC = cityById(CITY);

/** Feed files by the path the core reads them at. */
export type Feeds = Readonly<Record<string, Uint8Array>>;

const fixtureFiles = new WeakMap<
  RoutingGraph,
  { bytes: ArrayBuffer; feeds: Feeds }
>();

/** Decodes a fixture's graph file, keeping it and the feeds it routes with for `coreRoute`. */
export function decodeFixture(
  bytes: ArrayBuffer,
  feeds: Feeds = {},
): RoutingGraph {
  const decoded = decodeGraph(bytes, { hash: "0", keyHash: "0" });
  fixtureFiles.set(decoded, { bytes, feeds });
  return decoded;
}

/** A transit timetable where the core reads the city's. */
export function transitFeed(schedule: Uint8Array): Feeds {
  return { [`transit-schedule/${CITY}.bin`]: schedule };
}

// The fixtures build their departures with the local Date constructor, so the clock reads that zone.
export const RUNNER_TIME_ZONE =
  Intl.DateTimeFormat().resolvedOptions().timeZone;

/** A router over a `decodeFixture` graph that reads its files through `read`. */
export function fixtureCore(fixture: RoutingGraph, read: ReadFile): CoreCity {
  const files = fixtureFiles.get(fixture);
  if (files === undefined || NYC === null || NYC === undefined) {
    throw new Error("not a decodeFixture graph");
  }
  return new CoreCity(
    NYC,
    new Uint8Array(files.bytes),
    { hash: "0", keyHash: "0" },
    read,
  );
}

/** One search over a `decodeFixture` graph by the Rust core, as the worker runs it. */
export async function coreRoute(
  fixture: RoutingGraph,
  from: Snap,
  to: Snap,
  routeWeights: RouteWeights,
  {
    departure = new Date(CLOCK.dateMs),
    feeds,
    familiar = null,
  }: { departure?: Date; feeds?: Feeds; familiar?: FamiliarField | null } = {},
): Promise<RouteResult | null> {
  const served = feeds ?? fixtureFiles.get(fixture)?.feeds ?? {};
  const core = fixtureCore(fixture, async (path) => served[path] ?? null);
  core.setFamiliar(familiar);
  const clock = localClock(departure.getTime(), RUNNER_TIME_ZONE);
  await core.ready(clock, routeWeights);
  core.prepare(clock, routeWeights);
  return core.search(from, to, routeWeights);
}
