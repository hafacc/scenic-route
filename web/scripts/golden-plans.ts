// The rest of the worker's answers, from the core, for its golden tests, written beside each city's
// golden routes as shared/fixtures/routes/<city>.plans.json: sun and shade, walk familiarity, the
// pollen wind lean, full plans (geometry, shares, rides, alternatives, directions, Google pins), the
// route cache's slider brackets and the drag solver. Called by golden-routes.ts over the same trips.

import { readFile } from "node:fs/promises";
import { join } from "node:path";
import type { City } from "../src/cities";
import {
  DEFAULT_TOGGLES,
  effectiveWeights,
  type FactorAvailability,
  type Lens,
  type Toggles,
} from "../src/lenses/lenses";
import type { Wind } from "../src/pollen/wind";
import type { CoreCity, LocalClock } from "../src/routing/core";
import type { RouteWeights } from "../src/routing/cost";
import { buildDirections } from "../src/routing/directions";
import { familiarField, type WalkRecord } from "../src/routing/familiar";
import { edgeDurableKey, type RoutingGraph } from "../src/routing/graph";
import {
  decodePois,
  type PoiKind,
  type PoiSet,
  passedPois,
} from "../src/routing/pois";
import type { PlanReply } from "../src/routing/protocol";
import type { RouteClock } from "../src/routing/route-time";
import type { RouteResult } from "../src/routing/search";
import type { Snap } from "../src/routing/snap";
import { decodeSubway, type Subway } from "../src/subway/format";
import { diskTiles } from "./core-wasm";
import { PUBLIC_DIR } from "./data-units";
import { cardsRecord } from "./golden-cards";
import { prepareCore } from "./golden-routes";

// As components/shell-helpers.ts sets them for the directions panel.
const LANDMARK_PASS_METERS = 40;
const ART_PASS_METERS = 40;
const FAMILIAR_EDGES = 400;
const FAMILIAR_DAYS = 60;
const DAY_MS = 24 * 60 * 60 * 1000;
// Plans whose best route also records its whole path, not just the path's sums.
const FULL_PATHS = 3;

/** One hour's wind per route hour, fixed per region so the lean is reproducible. */
const WINDS: Readonly<Record<string, readonly (Wind | null)[]>> = {
  nyc: [
    { fromDeg: 250, speed: 6 },
    { fromDeg: 250, speed: 6 },
    { fromDeg: 200, speed: 3 },
  ],
  sf: [{ fromDeg: 290, speed: 7 }, { fromDeg: 280, speed: 4 }, null],
  stl: [
    { fromDeg: 180, speed: 4.5 },
    { fromDeg: 180, speed: 4.5 },
    { fromDeg: 160, speed: 2 },
  ],
  phl: [
    { fromDeg: 230, speed: 5 },
    { fromDeg: 230, speed: 5 },
    { fromDeg: 190, speed: 2.5 },
  ],
};

/** One sampled trip: the ends asked for, their snaps and its departure. */
export interface PlanTrip {
  // The points asked for, which the ends were snapped from.
  from: { lat: number; lng: number };
  to: { lat: number; lng: number };
  start: Snap;
  dest: Snap;
  departure: number; // index into the departures
}

/** What the plan recorder reads: the city, its graph and core, the trips, departures and lenses. */
export interface PlanContext {
  city: City;
  graph: RoutingGraph;
  core: CoreCity;
  trips: readonly PlanTrip[];
  departures: readonly { local: string; clock: RouteClock }[];
  lenses: readonly Lens[];
  available: FactorAvailability;
  random: () => number;
  recordInput: (path: string) => Promise<void>;
}

function stepCode(edge: number, forward: boolean): number {
  return forward ? edge : -(edge + 1);
}

function snapRecord(snap: Snap): unknown {
  return { edge: snap.edge, metersFromA: snap.metersFromA };
}

// Offsets from the first vertex keep the sums small, so a relative tolerance on them stays tight.
function pathRecord(
  path: RouteResult["path"],
  full: boolean,
): Record<string, unknown> {
  const count = path.lats.length;
  const firstLat = count > 0 ? path.lats[0] : 0;
  const firstLng = count > 0 ? path.lngs[0] : 0;
  let sumLat = 0;
  let sumLng = 0;
  let momentLat = 0;
  let momentLng = 0;
  for (let vertex = 0; vertex < count; vertex++) {
    const lat = path.lats[vertex] - firstLat;
    const lng = path.lngs[vertex] - firstLng;
    sumLat += lat;
    sumLng += lng;
    momentLat += vertex * lat;
    momentLng += vertex * lng;
  }
  return {
    count,
    first: count > 0 ? [firstLat, firstLng] : null,
    last: count > 0 ? [path.lats[count - 1], path.lngs[count - 1]] : null,
    sums: [sumLat, sumLng, momentLat, momentLng],
    ...(full
      ? { lats: Array.from(path.lats), lngs: Array.from(path.lngs) }
      : {}),
  };
}

function resultRecord(result: RouteResult, full = false): unknown {
  return {
    steps: result.steps.map((step) => stepCode(step.edge, step.forward)),
    endMeters: [
      result.steps[0]?.lengthMeters ?? 0,
      result.steps.at(-1)?.lengthMeters ?? 0,
    ],
    lengthMeters: result.lengthMeters,
    walkMeters: result.walkMeters,
    travelSeconds: result.travelSeconds,
    transitSeconds: result.transitSeconds,
    path: pathRecord(result.path, full),
    rides: result.rides.map((ride) => ({
      route: ride.route?.id ?? null,
      boardStation: ride.boardStation,
      alightStation: ride.alightStation,
      stops: ride.stops,
      waitSeconds: ride.waitSeconds,
      rideSeconds: ride.rideSeconds,
      departureSeconds: ride.departureSeconds,
    })),
    ferries: result.ferries,
    factors: result.factors,
    factorSeconds: result.factorSeconds,
    pricedSeconds: result.pricedSeconds,
    familiar: result.familiar,
    sheds: result.sheds,
    start: snapRecord(result.start),
    dest: snapRecord(result.dest),
  };
}

// The search's own record, as the golden routes keep.
function searchRecord(
  result: (RouteResult & { cost: number }) | null,
): unknown {
  return result === null
    ? null
    : {
        cost: result.cost,
        travelSeconds: result.travelSeconds,
        lengthMeters: result.lengthMeters,
        walkMeters: result.walkMeters,
        transitSeconds: result.transitSeconds,
        steps: result.steps.map((step) => stepCode(step.edge, step.forward)),
      };
}

async function loadPoiSets(
  ctx: PlanContext,
): Promise<{ kind: PoiKind; set: PoiSet; thresholdMeters: number }[]> {
  const read = async (folder: string, magic: string): Promise<PoiSet> => {
    const path = join(PUBLIC_DIR, `${folder}/${ctx.city.id}.bin`);
    await ctx.recordInput(path);
    const bytes = await readFile(path);
    return decodePois(
      bytes.buffer.slice(
        bytes.byteOffset,
        bytes.byteOffset + bytes.byteLength,
      ) as ArrayBuffer,
      magic,
    );
  };
  return [
    {
      kind: "landmark",
      set: await read("landmarks", "LMRK"),
      thresholdMeters: LANDMARK_PASS_METERS,
    },
    {
      kind: "art",
      set: await read("art", "ARTW"),
      thresholdMeters: ART_PASS_METERS,
    },
  ];
}

interface Variant {
  id: string;
  weights: RouteWeights;
}

function variant(
  ctx: PlanContext,
  lensId: string,
  toggles: Partial<Toggles>,
): Variant | null {
  const lens = ctx.lenses.find((candidate) => candidate.id === lensId);
  if (!lens) {
    return null;
  }
  const available = {
    ...ctx.available,
    familiar: toggles.familiar !== undefined,
  };
  const suffix = Object.values(toggles).join("+");
  return {
    id: suffix ? `${lensId}:${suffix}` : lensId,
    weights: effectiveWeights(
      lens,
      { ...DEFAULT_TOGGLES, ...toggles },
      available,
    ),
  };
}

// Edges walked by a sample of naturalist routes, so the familiar lenses have something to prefer or shun.
function familiarRecords(
  ctx: PlanContext,
  walked: readonly RouteResult[],
  now: number,
): [number, number, number][] {
  const keys: number[] = [];
  const seen = new Set<number>();
  for (const result of walked) {
    for (const step of result.steps) {
      const key = edgeDurableKey(ctx.graph, step.edge);
      if (key >= 0 && !seen.has(key)) {
        seen.add(key);
        keys.push(key);
      }
    }
  }
  // A seeded shuffle, then the first few hundred.
  for (let index = keys.length - 1; index > 0; index--) {
    const other = Math.floor(ctx.random() * (index + 1));
    [keys[index], keys[other]] = [keys[other], keys[index]];
  }
  return keys
    .slice(0, FAMILIAR_EDGES)
    .map((key) => [
      key,
      0.5 + Math.round(ctx.random() * 4500) / 1000,
      now - Math.floor(ctx.random() * FAMILIAR_DAYS * DAY_MS),
    ]);
}

function recordsMap(
  records: readonly [number, number, number][],
): Map<number, WalkRecord> {
  return new Map(records.map(([key, weight, at]) => [key, { weight, at }]));
}

// As the worker's dispatch answers a "plan": the wind lean when it applies, else a bare plan.
async function dispatchPlan(
  ctx: PlanContext,
  start: Snap,
  dest: Snap,
  clock: RouteClock,
  weights: RouteWeights,
  wind: readonly (Wind | null)[] | undefined,
): Promise<{ reply: PlanReply; local: LocalClock }> {
  const { local } = await prepareCore(ctx.core, clock.dateMs, weights);
  const reply = await ctx.core.plan(
    { start, dest, clock: local, weights, wind },
    diskTiles(PUBLIC_DIR, ctx.recordInput),
    () => {},
  );
  if (reply === null) {
    throw new Error("a plan nothing overtook was dropped");
  }
  return { reply, local };
}

function planRecord(
  ctx: PlanContext,
  { reply, local }: { reply: PlanReply; local: LocalClock },
  weights: RouteWeights,
  pois: { kind: PoiKind; set: PoiSet; thresholdMeters: number }[],
  fullPath: boolean,
  cards: {
    lensId: string;
    trip: PlanTrip;
    tracks: Subway | null;
    into: unknown[];
    key: Record<string, unknown>;
  },
): Record<string, unknown> {
  const { graph } = ctx;
  const routes = reply.routes.map((route) => ({
    route,
    directions: buildDirections(graph, route.result, {
      collapseLinearCrossings: true,
      passed: passedPois(graph, route.result, pois),
    }),
    waypoints: ctx.core.waypoints(local, weights, route.result.steps),
  }));
  const lens = ctx.lenses.find((candidate) => candidate.id === cards.lensId);
  if (lens === undefined) {
    throw new Error(`no lens ${cards.lensId}`);
  }
  cards.into.push({
    ...cards.key,
    ...cardsRecord(
      graph,
      cards.tracks,
      lens,
      weights,
      reply,
      { from: cards.trip.from, to: cards.trip.to },
      routes[0]?.directions ?? null,
      routes[0]?.waypoints ?? null,
    ),
  });
  return {
    routes: routes.map(({ route, directions, waypoints }, index) => ({
      result: resultRecord(route.result, fullPath && index === 0),
      scenicScore: route.scenicScore,
      colorFactor: route.colorFactor,
      directions,
      waypoints,
    })),
    bestByFactor: reply.bestByFactor,
    searches: reply.searches,
    // Timings and fetch counts depend on the machine and what was cached; these two do not.
    wind:
      reply.wind === undefined
        ? null
        : { nearEdges: reply.wind.nearEdges, plans: reply.wind.plans },
  };
}

// The agency track shapes rides are drawn along, read only where the graph has rail, as the map does.
async function loadTracks(ctx: PlanContext): Promise<Subway | null> {
  if (ctx.graph.boardEdges.length === 0) {
    return null;
  }
  const path = join(PUBLIC_DIR, `subway/${ctx.city.id}.bin`);
  await ctx.recordInput(path);
  const bytes = await readFile(path);
  return decodeSubway(
    bytes.buffer.slice(
      bytes.byteOffset,
      bytes.byteOffset + bytes.byteLength,
    ) as ArrayBuffer,
  );
}

/**
 * Plans a sample of the trips through the worker's core, each with one lens variant, and returns
 * what the plans golden records: the plans and their cards, the wind plans, the shade and
 * familiar rows, the route cache sequences and the drags.
 */
export async function recordPlans(
  ctx: PlanContext,
  naturalistRoutes: readonly (RouteResult | null)[],
): Promise<Record<string, unknown>> {
  const { city, core, trips, departures } = ctx;
  const pois = await loadPoiSets(ctx);
  const tracks = await loadTracks(ctx);
  const cards: unknown[] = [];
  const now = departures[0].clock.dateMs;

  const shadeVariants = [
    variant(ctx, "naturalist", { sun: "sun" }),
    variant(ctx, "naturalist", { sun: "shade" }),
    variant(ctx, "rain", { sun: "shade" }),
  ].filter((entry): entry is Variant => entry !== null);
  const familiarVariants = [
    variant(ctx, "naturalist", { familiar: "familiar" }),
    variant(ctx, "naturalist", { familiar: "new" }),
  ].filter((entry): entry is Variant => entry !== null);

  const familiar = familiarRecords(
    ctx,
    naturalistRoutes.filter(
      (route, index): route is RouteResult => route !== null && index % 6 === 1,
    ),
    now,
  );
  const field = familiarField(ctx.graph, recordsMap(familiar), now);

  // Per trip and variant, the plain search, as the golden routes record each lens's best.
  const searched = async (
    variants: readonly Variant[],
    pick: (index: number) => boolean,
  ): Promise<Record<string, unknown>[]> => {
    const rows: Record<string, unknown>[] = trips.map(() => ({}));
    for (const [slot, departure] of departures.entries()) {
      for (const { id, weights } of variants) {
        await prepareCore(core, departure.clock.dateMs, weights);
        for (const [index, trip] of trips.entries()) {
          if (trip.departure === slot && pick(index)) {
            rows[index][id] = searchRecord(
              core.search(trip.start, trip.dest, weights),
            );
          }
        }
      }
    }
    return rows;
  };

  const shadeRows = await searched(shadeVariants, (index) => index % 3 === 0);
  core.setFamiliar(field);
  const familiarRows = await searched(
    familiarVariants,
    (index) => index % 3 === 1,
  );
  core.setFamiliar(null);

  // Full plans: each picked trip takes the next variant in turn, the city's lenses and the toggled ones.
  const planVariants: Variant[] = [
    ...ctx.lenses
      .map((lens) => variant(ctx, lens.id, {}))
      .filter((entry): entry is Variant => entry !== null),
    ...shadeVariants,
    ...familiarVariants,
  ];
  const plans: unknown[] = [];
  let planned = 0;
  for (const [index, trip] of trips.entries()) {
    if (index % 16 !== 2) {
      continue;
    }
    const chosen = planVariants[planned % planVariants.length];
    const usesFamiliar = chosen.weights.familiar !== 0;
    core.setFamiliar(usesFamiliar ? field : null);
    const clock = departures[trip.departure].clock;
    const reply = await dispatchPlan(
      ctx,
      trip.start,
      trip.dest,
      clock,
      chosen.weights,
      undefined,
    );
    plans.push({
      trip: index,
      variant: chosen.id,
      ...planRecord(ctx, reply, chosen.weights, pois, planned < FULL_PATHS, {
        lensId: chosen.id.split(":")[0],
        trip,
        tracks,
        into: cards,
        key: { trip: index, variant: chosen.id },
      }),
    });
    planned += 1;
  }
  core.setFamiliar(null);

  // The pollen lens leaned by the fixed winds; the first trip is planned twice, the second reusing the first's rows.
  const winds = WINDS[city.id] ?? [];
  const pollen = variant(ctx, "pollen", {});
  const windPlans: unknown[] = [];
  if (pollen !== null) {
    let first = true;
    for (const [index, trip] of trips.entries()) {
      if (index % 50 !== 5) {
        continue;
      }
      const clock = departures[trip.departure].clock;
      const repeats: RouteClock[] = first
        ? [clock, { tick: clock.tick + 1, dateMs: clock.dateMs + 60_000 }]
        : [clock];
      first = false;
      for (const [repeat, at] of repeats.entries()) {
        const reply = await dispatchPlan(
          ctx,
          trip.start,
          trip.dest,
          at,
          pollen.weights,
          winds,
        );
        windPlans.push({
          trip: index,
          repeat,
          dateMs: at.dateMs,
          ...planRecord(ctx, reply, pollen.weights, pois, false, {
            lensId: "pollen",
            trip,
            tracks,
            into: cards,
            key: { trip: index, variant: pollen.id, repeat, wind: true },
          }),
        });
      }
    }
    core.clearWind();
  }

  // The route cache: one slider moved at a time brackets the path; a gate or a reset starts over.
  const natural = variant(ctx, "naturalist", {}) as Variant;
  const sequences: unknown[] = [];
  for (const [index, trip] of trips.entries()) {
    if (index % 50 !== 7) {
      continue;
    }
    const clock = departures[trip.departure].clock;
    const frames: { weights: RouteWeights; reset?: boolean }[] = [
      1, 0.5, 0.25, 0.5, 0.75, 0.375, 1,
    ].map((scale) => ({
      weights: { ...natural.weights, tree: natural.weights.tree * scale },
    }));
    frames.push({ weights: { ...natural.weights, allowFerries: false } });
    frames.push({
      weights: { ...natural.weights, allowFerries: false, highway: 0 },
    });
    frames.push({
      weights: { ...natural.weights, allowFerries: false, highway: 0 },
      reset: true,
    });
    frames.push({ weights: { ...natural.weights, tree: 0.3, highway: 1 } });
    core.resetCache();
    const recorded: unknown[] = [];
    for (const frame of frames) {
      if (frame.reset) {
        core.resetCache();
      }
      const { local } = await prepareCore(core, clock.dateMs, frame.weights);
      const { result, changed } = core.route(
        trip.start,
        trip.dest,
        local,
        frame.weights,
      );
      recorded.push({
        // Only what differs from the naturalist lens, to keep the file small.
        weights: Object.fromEntries(
          Object.entries(frame.weights).filter(
            ([key, value]) =>
              natural.weights[key as keyof RouteWeights] !== value,
          ),
        ),
        reset: frame.reset ?? false,
        changed,
        steps:
          result === null
            ? null
            : result.steps.map((step) => stepCode(step.edge, step.forward)),
      });
    }
    sequences.push({ trip: index, frames: recorded });
  }

  // Drags: a dest drag rooted at the start, and a start drag rooted at the dest that runs the sun back.
  const sunny = variant(ctx, "naturalist", { sun: "sun" }) ?? natural;
  const drags: unknown[] = [];
  for (const [index, trip] of trips.entries()) {
    if (index % 50 !== 11) {
      continue;
    }
    const clock = departures[trip.departure].clock;
    const others = [1, 2, 0].map(
      (offset) => trips[(index + offset) % trips.length],
    );
    for (const which of ["dest", "start"] as const) {
      const weights = which === "dest" ? natural.weights : sunny.weights;
      await prepareCore(core, clock.dateMs, weights);
      const drawn = core.search(trip.start, trip.dest, weights);
      const anchor = which === "dest" ? trip.start : trip.dest;
      const anchorSeconds = which === "dest" ? 0 : (drawn?.travelSeconds ?? 0);
      core.dragStart(which);
      const frames: unknown[] = [];
      for (const other of others) {
        const moving = which === "dest" ? other.dest : other.start;
        const { local } = await prepareCore(core, clock.dateMs, weights);
        const { result } = core.dragMove(
          anchor,
          moving,
          local,
          weights,
          anchorSeconds,
        );
        frames.push({
          moving: snapRecord(moving),
          result: result === null ? null : resultRecord(result),
        });
      }
      core.dragEnd();
      drags.push({
        trip: index,
        which,
        variant: which === "dest" ? natural.id : sunny.id,
        anchor: snapRecord(anchor),
        anchorSeconds,
        frames,
      });
    }
  }

  return {
    cards,
    familiar: { now, records: familiar },
    variants: Object.fromEntries(
      [...planVariants, ...(pollen ? [pollen] : [])].map(({ id, weights }) => [
        id,
        weights,
      ]),
    ),
    shade: Object.fromEntries(
      shadeRows.flatMap((row, index) =>
        Object.keys(row).length > 0 ? [[String(index), row]] : [],
      ),
    ),
    familiarRoutes: Object.fromEntries(
      familiarRows.flatMap((row, index) =>
        Object.keys(row).length > 0 ? [[String(index), row]] : [],
      ),
    ),
    plans,
    winds,
    windPlans,
    routeCache: sequences,
    drags,
  };
}
