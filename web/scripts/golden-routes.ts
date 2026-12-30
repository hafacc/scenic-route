// Golden routes: the core's router (through its WebAssembly build, as the web runs it) over a fixed,
// seeded trip set in each city, for every lens the city offers, written to
// shared/fixtures/routes/<city>.json as regression fixtures of the core.
//   bun run golden-routes [--trips N] [--check] [cities…]
// Reads the local graphs and feeds in public/ (never LFS, never the tiler); run `bun run pull-feeds`
// first. Each file records the sha256 of every file the run read, so a rebuilt graph or a new feed
// shows up as a changed input rather than as a mystery diff. `--check` compares with the committed
// files instead of writing them.

import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { join, relative } from "node:path";
import { CITIES, type City, cityById } from "../src/cities";
import {
  DEFAULT_TOGGLES,
  effectiveWeights,
  graphFactors,
  lensesForCity,
} from "../src/lenses/lenses";
import type { CoreCity, LocalClock, PrepareReport } from "../src/routing/core";
import type { RouteWeights } from "../src/routing/cost";
import {
  decodeCityGraph,
  FORMAT_VERSION,
  type GraphIdentity,
  type RoutingGraph,
} from "../src/routing/graph";
import type { RouteResult } from "../src/routing/search";
import {
  buildSnapIndex,
  haversineMeters,
  type Snap,
  type SnapIndex,
  snapPair,
} from "../src/routing/snap";
import { diskReader, startCore } from "./core-wasm";
import { PUBLIC_DIR } from "./data-units";
import { recordPlans } from "./golden-plans";
import { FIXTURES_DIR, writeFixture } from "./shared-json";

const SEED = 20261130;
const DEFAULT_TRIPS = 300;
// Straight-line lengths are spread evenly over this range.
const MIN_TRIP_METERS = 200;
const MAX_TRIP_METERS = 5000;
// How far a sampled end may sit from the length it was drawn for.
const LENGTH_TOLERANCE = 0.1;
const END_TRIES = 5000;
// A spring weekday, local to each city: inside the standing timetables (open-ended records) and in
// pollen season, so every lens and every timetable takes part.
const DEPARTURE_DAY = { year: 2027, month: 4, day: 21 };
// Local hours and minutes; trips take them in turn.
const DEPARTURES: readonly (readonly [number, number])[] = [
  [8, 0],
  [12, 30],
  [17, 45],
  [22, 15],
];

// mulberry32, as tests/route-sampling.test.ts seeds its trips.
function seededRandom(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let mixed = state;
    mixed = Math.imul(mixed ^ (mixed >>> 15), mixed | 1);
    mixed ^= mixed + Math.imul(mixed ^ (mixed >>> 7), mixed | 61);
    return ((mixed ^ (mixed >>> 14)) >>> 0) / 4294967296;
  };
}

const round6 = (value: number): number => Math.round(value * 1e6) / 1e6;

// Every file the core reads is hashed once.
const inputs = new Map<string, { sha256: string; bytes: number }>();

async function recordInput(path: string): Promise<void> {
  const key = relative(PUBLIC_DIR, path);
  if (!inputs.has(key)) {
    const bytes = await readFile(path).catch(() => null);
    if (bytes !== null) {
      inputs.set(key, {
        sha256: createHash("sha256").update(bytes).digest("hex"),
        bytes: bytes.byteLength,
      });
    }
  }
}

// Relative, as crates/core/tests holds the core: these are sums of a few thousand terms.
const TOLERANCE = 1e-9;
const SHOWN_DIFFERENCES = 20;

// Where `value` departs from `expected`: numbers within the tolerance, everything else exactly.
function differences(
  value: unknown,
  expected: unknown,
  path: string,
  found: string[],
): void {
  if (found.length >= SHOWN_DIFFERENCES) {
    return;
  }
  if (typeof value === "number" && typeof expected === "number") {
    const scale = Math.max(Math.abs(value), Math.abs(expected));
    if (value !== expected && Math.abs(value - expected) > TOLERANCE * scale) {
      found.push(`${path}: ${value} vs ${expected}`);
    }
  } else if (Array.isArray(value) && Array.isArray(expected)) {
    if (value.length !== expected.length) {
      found.push(`${path}: ${value.length} items vs ${expected.length}`);
    }
    for (
      let index = 0;
      index < Math.min(value.length, expected.length);
      index++
    ) {
      differences(value[index], expected[index], `${path}[${index}]`, found);
    }
  } else if (
    value !== null &&
    expected !== null &&
    typeof value === "object" &&
    typeof expected === "object" &&
    !Array.isArray(value) &&
    !Array.isArray(expected)
  ) {
    const left = value as Record<string, unknown>;
    const right = expected as Record<string, unknown>;
    for (const key of new Set([...Object.keys(left), ...Object.keys(right)])) {
      differences(left[key], right[key], `${path}.${key}`, found);
    }
  } else if (value !== expected) {
    found.push(
      `${path}: ${JSON.stringify(value)} vs ${JSON.stringify(expected)}`,
    );
  }
}

/** Writes a fixture, or with `check` returns where it departs from the committed one. */
async function settle(
  check: boolean,
  path: string,
  value: unknown,
): Promise<string[]> {
  if (!check) {
    console.log(`-> ${await writeFixture(path, value)}`);
    return [];
  }
  const committed: unknown = JSON.parse(
    await readFile(join(FIXTURES_DIR, path), "utf8"),
  );
  const found: string[] = [];
  differences(JSON.parse(JSON.stringify(value)), committed, path, found);
  return found;
}

/** Fetches what a departure reads, then builds its fields. */
export async function prepareCore(
  core: CoreCity,
  dateMs: number,
  weights: RouteWeights,
): Promise<{ local: LocalClock; report: PrepareReport }> {
  const { localClock } = await import("../src/routing/core");
  const local = localClock(dateMs, core.city.timeZone);
  await core.ready(local, weights);
  return { local, report: core.prepare(local, weights) };
}

interface Trip {
  from: { lat: number; lng: number };
  to: { lat: number; lng: number };
  straightMeters: number;
  departure: number; // index into DEPARTURES
  start: Snap;
  dest: Snap;
}

function nodePoint(
  graph: RoutingGraph,
  node: number,
): { lat: number; lng: number } {
  return {
    lat: round6(graph.originLat + graph.nodeQy[node] * graph.scale),
    lng: round6(graph.originLng + graph.nodeQx[node] * graph.scale),
  };
}

// Ends drawn from the graph's nodes, a target length first so short and long trips come out even.
function pickTrips(
  graph: RoutingGraph,
  index: SnapIndex,
  count: number,
  reachable: (start: Snap, dest: Snap) => boolean,
): Trip[] {
  const random = seededRandom(SEED);
  const trips: Trip[] = [];
  let attempts = 0;
  while (trips.length < count) {
    attempts += 1;
    if (attempts > count * 50) {
      throw new Error(`only ${trips.length} of ${count} trips found`);
    }
    const target =
      MIN_TRIP_METERS + random() * (MAX_TRIP_METERS - MIN_TRIP_METERS);
    const from = nodePoint(graph, Math.floor(random() * graph.nodeCount));
    let to: { lat: number; lng: number } | null = null;
    let straightMeters = 0;
    for (let tries = 0; tries < END_TRIES && to === null; tries++) {
      const candidate = nodePoint(
        graph,
        Math.floor(random() * graph.nodeCount),
      );
      straightMeters = haversineMeters(
        from.lat,
        from.lng,
        candidate.lat,
        candidate.lng,
      );
      if (Math.abs(straightMeters - target) <= target * LENGTH_TOLERANCE) {
        to = candidate;
      }
    }
    if (to === null) {
      continue;
    }
    const pair = snapPair(graph, index, from, to);
    if (!pair.ok || !reachable(pair.start, pair.dest)) {
      continue;
    }
    trips.push({
      from,
      to,
      straightMeters: Math.round(straightMeters),
      departure: trips.length % DEPARTURES.length,
      start: pair.start,
      dest: pair.dest,
    });
  }
  return trips;
}

// Negative for an edge walked b to a: -(edge + 1).
function stepCode(edge: number, forward: boolean): number {
  return forward ? edge : -(edge + 1);
}

function snapRecord(snap: Snap): unknown {
  return { edge: snap.edge, metersFromA: snap.metersFromA };
}

async function loadCity(
  city: City,
): Promise<{ graph: RoutingGraph; graphPath: string }> {
  const graphPath = join(PUBLIC_DIR, `routing/${city.id}.bin`);
  const versionPath = join(PUBLIC_DIR, `routing/${city.id}.version.json`);
  await recordInput(graphPath);
  await recordInput(versionPath);
  const bytes = await readFile(graphPath);
  const identity = JSON.parse(
    await readFile(versionPath, "utf8"),
  ) as GraphIdentity;
  // The city's pier and platform caps come with it, as the app's worker decodes it.
  const graph = decodeCityGraph(
    city.id,
    bytes.buffer.slice(
      bytes.byteOffset,
      bytes.byteOffset + bytes.byteLength,
    ) as ArrayBuffer,
    identity,
  );
  return { graph, graphPath };
}

/** Routes and plans one city; with `check`, returns where they depart from the committed fixtures. */
export async function goldenCity(
  city: City,
  count: number,
  check: boolean,
): Promise<string[]> {
  const started = performance.now();
  inputs.clear();
  // The departures are built as wall-clock times, so be a device in the city's zone.
  process.env.TZ = city.timeZone;
  await startCore();
  const { CoreCity } = await import("../src/routing/core");
  const { graph, graphPath } = await loadCity(city);
  const index = buildSnapIndex(graph);
  const core = new CoreCity(
    city,
    new Uint8Array(await readFile(graphPath)),
    { hash: graph.hash, keyHash: graph.keyHash },
    diskReader(PUBLIC_DIR, recordInput),
  );

  const departures = DEPARTURES.map(([hour, minute]) => {
    const dateMs = new Date(
      DEPARTURE_DAY.year,
      DEPARTURE_DAY.month - 1,
      DEPARTURE_DAY.day,
      hour,
      minute,
    ).getTime();
    return {
      local: `${String(hour).padStart(2, "0")}:${String(minute).padStart(2, "0")}`,
      clock: { tick: Math.floor(dateMs / 60_000), dateMs },
    };
  });

  const lenses = lensesForCity(city, new Date(departures[0].clock.dateMs));
  const available = {
    ...graphFactors(graph),
    familiar: false,
    pollen: city.overlays.includes("pollen"),
  };
  const weightsByLens = new Map<string, RouteWeights>(
    lenses.map((lens) => [
      lens.id,
      effectiveWeights(lens, DEFAULT_TOGGLES, available),
    ]),
  );

  // Reachable on foot alone, so no trip depends on a timetable to have an answer at all.
  const walkOnly: RouteWeights = {
    ...effectiveWeights(lenses[0], DEFAULT_TOGGLES, available),
    allowFerries: false,
    allowTransit: false,
  };
  await prepareCore(core, departures[0].clock.dateMs, walkOnly);
  const trips = pickTrips(
    graph,
    index,
    count,
    (start, dest) => core.search(start, dest, walkOnly) !== null,
  );
  const picked = performance.now();

  const routes: Record<string, unknown>[] = trips.map(() => ({}));
  // Kept for the plans file, which draws its familiar walks from them.
  const naturalist: (RouteResult | null)[] = trips.map(() => null);
  const fields: Record<string, Record<string, Record<string, boolean>>> = {};
  for (const [slot, departure] of departures.entries()) {
    for (const lens of lenses) {
      const weights = weightsByLens.get(lens.id) as RouteWeights;
      const { report } = await prepareCore(
        core,
        departure.clock.dateMs,
        weights,
      );
      (fields[departure.local] ??= {})[lens.id] = report.fields;
      for (const [tripIndex, trip] of trips.entries()) {
        if (trip.departure !== slot) {
          continue;
        }
        const result = core.search(trip.start, trip.dest, weights);
        if (lens.id === "naturalist") {
          naturalist[tripIndex] = result;
        }
        routes[tripIndex][lens.id] =
          result === null
            ? null
            : {
                cost: result.cost,
                travelSeconds: result.travelSeconds,
                lengthMeters: result.lengthMeters,
                walkMeters: result.walkMeters,
                transitSeconds: result.transitSeconds,
                steps: result.steps.map((step) =>
                  stepCode(step.edge, step.forward),
                ),
              };
      }
    }
  }
  const routed = performance.now();

  const found = await settle(check, `routes/${city.id}.json`, {
    city: city.id,
    timeZone: city.timeZone,
    seed: SEED,
    graph: {
      file: `routing/${city.id}.bin`,
      formatVersion: FORMAT_VERSION,
      hash: graph.hash,
      keyHash: graph.keyHash,
      nodes: graph.nodeCount,
      edges: graph.edgeCount,
    },
    // Paths under web/public/; a route can only be reproduced from these exact bytes.
    inputs: Object.fromEntries(inputs),
    departureDay: `${DEPARTURE_DAY.year}-${String(DEPARTURE_DAY.month).padStart(2, "0")}-${String(DEPARTURE_DAY.day).padStart(2, "0")}`,
    departures: departures.map(({ local, clock }) => ({
      local,
      dateMs: clock.dateMs,
    })),
    // Which time-dependent fields were built for each departure and lens.
    fields,
    lenses: Object.fromEntries(weightsByLens),
    // Each route's `steps` are edge indices into this exact graph, -(edge + 1) for one walked b to a.
    trips: trips.map((trip, tripIndex) => ({
      from: trip.from,
      to: trip.to,
      straightMeters: trip.straightMeters,
      departure: departures[trip.departure].local,
      start: snapRecord(trip.start),
      dest: snapRecord(trip.dest),
      routes: routes[tripIndex],
    })),
  });
  console.log(
    `${city.id}: ${trips.length} trips x ${lenses.length} lenses; picked in ${((picked - started) / 1000).toFixed(1)} s, routed in ${((routed - picked) / 1000).toFixed(1)} s`,
  );

  const plans = await recordPlans(
    {
      city,
      graph,
      core,
      trips,
      departures,
      lenses,
      available,
      random: seededRandom(SEED + 1),
      recordInput,
    },
    naturalist,
  );
  const { cards, ...planned } = plans;
  found.push(
    ...(await settle(check, `routes/${city.id}.cards.json`, {
      city: city.id,
      graph: { hash: graph.hash, keyHash: graph.keyHash },
      // Every file the plans read, the track shapes among them.
      inputs: Object.fromEntries(inputs),
      cards,
    })),
  );
  found.push(
    ...(await settle(check, `routes/${city.id}.plans.json`, {
      city: city.id,
      timeZone: city.timeZone,
      graph: {
        file: `routing/${city.id}.bin`,
        hash: graph.hash,
        keyHash: graph.keyHash,
      },
      // Every file the base routes and these read, including the shade bins, POIs and pollen tiles.
      inputs: Object.fromEntries(inputs),
      departureDay: `${DEPARTURE_DAY.year}-${String(DEPARTURE_DAY.month).padStart(2, "0")}-${String(DEPARTURE_DAY.day).padStart(2, "0")}`,
      departures: departures.map(({ local, clock }) => ({
        local,
        dateMs: clock.dateMs,
      })),
      ...planned,
    })),
  );
  console.log(
    `${city.id}: plans in ${((performance.now() - routed) / 1000).toFixed(1)} s`,
  );
  return found;
}

if (import.meta.main) {
  const args = process.argv.slice(2);
  const tripsFlag = args.indexOf("--trips");
  const check = args.includes("--check");
  const count = tripsFlag === -1 ? DEFAULT_TRIPS : Number(args[tripsFlag + 1]);
  const named = args.filter(
    (arg, at) =>
      !arg.startsWith("--") && (tripsFlag === -1 || at !== tripsFlag + 1),
  );
  const cities = named.length === 0 ? CITIES : named.map((id) => cityById(id));
  let failed = false;
  for (const city of cities) {
    if (city === null) {
      throw new Error(
        `no such city; one of ${CITIES.map(({ id }) => id).join(", ")}`,
      );
    }
    const found = await goldenCity(city, count, check);
    for (const line of found) {
      console.log(`  ${line}`);
    }
    failed ||= found.length > 0;
  }
  if (failed) {
    process.exit(1);
  }
}
