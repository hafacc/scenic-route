// Wind near the route: plan once on the round core, recompute the wind-leaned pollen only for the
// edges a detour could reach, from the z14 pollen-field tiles the map draws, and plan again on it.

import { DISPLAY_FULL, dequantize, fullScale } from "../pollen/scale";
import { CARRIED, FAN_DEGREES, TAP_METERS, TAP_WEIGHTS } from "../pollen/tail";
import { tailWeight, type Wind } from "../pollen/wind";
import { FIXED_FACTORS, type Plan } from "./alternatives";
import { GATE_KEYS, INTERNAL_FLAGS, type RouteWeights } from "./cost";
import type { FactorKey } from "./factors";
import { edgePath, type RoutingGraph, TUNNEL_FLAG } from "./graph";
import { NodeHeap } from "./node-heap";
import type { PollenField, PollenWind } from "./pollen";
import type { RouteResult } from "./search";
import type { Snap } from "./snap";

/** Walking-network distance around a route within which edges get wind-leaned values. */
export const NEAR_METERS = 600;

const KIND_MASK = 0x7;
const LAST_WALK_KIND = 3;
const TILE_SIZE = 256;
const ZOOM = 14;
const WORLD_PIXELS = TILE_SIZE * 2 ** ZOOM;
const SAMPLE_METERS = 5;
const METERS_PER_DEGREE_LAT = 111_320;
const EARTH_CIRCUMFERENCE = 40_075_016.686;
const HOUR_MS = 60 * 60 * 1000;
// Tiles are fetched this far around a near edge: the farthest tap, its fan and a bilinear read.
const TILE_REACH_METERS = 300;
const PLANE_CACHE = 16;
// Tiles loaded at once, each with all its layers: at most eight fetches on the wire.
const TILES_AT_ONCE = 2;

/** A z14 pollen-field tile's RGBA bytes, or null where the tile does not exist (404). */
export type TileLoader = (
  layer: number,
  tileX: number,
  tileY: number,
) => Promise<Uint8ClampedArray | null>;

/** Whether an edge is walked in the open, as the tiler's per-edge rows count it. */
export function isOpenWalk(graph: RoutingGraph, edge: number): boolean {
  return (
    (graph.edgeKindSide[edge] & KIND_MASK) <= LAST_WALK_KIND &&
    (graph.edgeFlags[edge] & TUNNEL_FLAG) === 0
  );
}

function isWalk(graph: RoutingGraph, edge: number): boolean {
  return (graph.edgeKindSide[edge] & KIND_MASK) <= LAST_WALK_KIND;
}

/** Both end nodes of every walking step of the routes. */
export function walkNodes(
  graph: RoutingGraph,
  routes: readonly (RouteResult | null)[],
): Set<number> {
  const nodes = new Set<number>();
  for (const route of routes) {
    for (const step of route?.steps ?? []) {
      if (isWalk(graph, step.edge)) {
        nodes.add(graph.edgeNodeA[step.edge]);
        nodes.add(graph.edgeNodeB[step.edge]);
      }
    }
  }
  return nodes;
}

/**
 * Marks in `mask` every open walking edge with an end node within `radius` meters of walking
 * network from a seed node; returns how many it newly marked.
 */
export function markNear(
  graph: RoutingGraph,
  seeds: Iterable<number>,
  radius: number,
  mask: Uint8Array,
): number {
  const distance = new Map<number, number>();
  const heap = new NodeHeap(1024);
  for (const seed of seeds) {
    distance.set(seed, 0);
    heap.push(0, seed);
  }
  let marked = 0;
  while (heap.length > 0) {
    const meters = heap.peekKey();
    const node = heap.pop();
    if (meters > (distance.get(node) ?? Number.POSITIVE_INFINITY)) {
      continue;
    }
    for (let slot = graph.csr[node]; slot < graph.csr[node + 1]; slot++) {
      const edge = graph.adjacency[slot];
      if (!isWalk(graph, edge)) {
        continue;
      }
      if (mask[edge] === 0 && isOpenWalk(graph, edge)) {
        mask[edge] = 1;
        marked += 1;
      }
      const other =
        graph.edgeNodeA[edge] === node
          ? graph.edgeNodeB[edge]
          : graph.edgeNodeA[edge];
      const reached = meters + graph.edgeLength[edge];
      if (
        reached <= radius &&
        reached < (distance.get(other) ?? Number.POSITIVE_INFINITY)
      ) {
        distance.set(other, reached);
        heap.push(reached, other);
      }
    }
  }
  return marked;
}

/** The global z14 pixel x of a longitude. */
export function pixelX(lng: number): number {
  return ((lng + 180) / 360) * WORLD_PIXELS;
}

/** The global z14 pixel y of a latitude. */
export function pixelY(lat: number): number {
  const sin = Math.sin((lat * Math.PI) / 180);
  return (0.5 - Math.log((1 + sin) / (1 - sin)) / (4 * Math.PI)) * WORLD_PIXELS;
}

function pixelsPerMeter(lat: number): number {
  return WORLD_PIXELS / (EARTH_CIRCUMFERENCE * Math.cos((lat * Math.PI) / 180));
}

// A segment's length in meters on the local tangent plane at its middle, as the tiler's.
function segmentMeters(
  lng0: number,
  lat0: number,
  lng1: number,
  lat1: number,
): number {
  const middle = (((lat0 + lat1) / 2) * Math.PI) / 180;
  const east = (lng1 - lng0) * METERS_PER_DEGREE_LAT * Math.cos(middle);
  const north = (lat1 - lat0) * METERS_PER_DEGREE_LAT;
  return Math.hypot(east, north);
}

/**
 * The edge's sample points in z14 pixels: the middles of equal parts no longer than 5 m, placed
 * between the vertices' pixels (over one edge the projection is linear to well under a pixel).
 */
export function edgeSamples(
  lngs: ArrayLike<number>,
  lats: ArrayLike<number>,
): { xs: Float64Array; ys: Float64Array } {
  const vertices = lngs.length;
  const lengths = new Float64Array(Math.max(0, vertices - 1));
  const vertexX = new Float64Array(vertices);
  const vertexY = new Float64Array(vertices);
  let total = 0;
  for (let vertex = 0; vertex < vertices; vertex++) {
    vertexX[vertex] = pixelX(lngs[vertex]);
    vertexY[vertex] = pixelY(lats[vertex]);
    if (vertex + 1 < vertices) {
      lengths[vertex] = segmentMeters(
        lngs[vertex],
        lats[vertex],
        lngs[vertex + 1],
        lats[vertex + 1],
      );
      total += lengths[vertex];
    }
  }
  const parts = Math.max(1, Math.ceil(total / SAMPLE_METERS));
  const xs = new Float64Array(parts);
  const ys = new Float64Array(parts);
  let segment = 0;
  let before = 0;
  for (let part = 0; part < parts; part++) {
    const along = (total * (part + 0.5)) / parts;
    while (segment + 1 < lengths.length && before + lengths[segment] < along) {
      before += lengths[segment];
      segment += 1;
    }
    const length = lengths[segment] ?? 0;
    if (length > 0) {
      const fraction = Math.min(1, Math.max(0, (along - before) / length));
      xs[part] =
        vertexX[segment] + (vertexX[segment + 1] - vertexX[segment]) * fraction;
      ys[part] =
        vertexY[segment] + (vertexY[segment + 1] - vertexY[segment]) * fraction;
    } else {
      const vertex = Math.min(segment, vertices - 1);
      xs[part] = vertexX[vertex];
      ys[part] = vertexY[vertex];
    }
  }
  return { xs, ys };
}

/** The day's summed pollen level per pixel over the given tiles; anything outside them reads 0. */
export class Mosaic {
  // One plane spanning the tiles, so a read is plain indexing; a lookup per tile read was most of
  // the windy values' time in JavaScriptCore.
  private readonly plane: Float32Array;
  private readonly originX: number;
  private readonly originY: number;
  private readonly width: number;
  private readonly height: number;

  constructor(planes: ReadonlyMap<string, Float32Array | null>) {
    const tiles = [...planes].map(([tile, plane]) => {
      const [tileX, tileY] = tile.split("/").map(Number);
      return { tileX, tileY, plane };
    });
    const present = tiles.filter(
      (tile): tile is { tileX: number; tileY: number; plane: Float32Array } =>
        tile.plane !== null,
    );
    const lowX = Math.min(...present.map(({ tileX }) => tileX));
    const lowY = Math.min(...present.map(({ tileY }) => tileY));
    const columns =
      present.length > 0
        ? Math.max(...present.map(({ tileX }) => tileX)) - lowX + 1
        : 0;
    const rows =
      present.length > 0
        ? Math.max(...present.map(({ tileY }) => tileY)) - lowY + 1
        : 0;
    this.originX = present.length > 0 ? lowX * TILE_SIZE : 0;
    this.originY = present.length > 0 ? lowY * TILE_SIZE : 0;
    this.width = columns * TILE_SIZE;
    this.height = rows * TILE_SIZE;
    this.plane = new Float32Array(this.width * this.height);
    for (const { tileX, tileY, plane } of present) {
      const left = (tileX - lowX) * TILE_SIZE;
      const top = (tileY - lowY) * TILE_SIZE;
      for (let row = 0; row < TILE_SIZE; row++) {
        this.plane.set(
          plane.subarray(row * TILE_SIZE, (row + 1) * TILE_SIZE),
          (top + row) * this.width + left,
        );
      }
    }
  }

  private pixel(px: number, py: number): number {
    return px < 0 || py < 0 || px >= this.width || py >= this.height
      ? 0
      : this.plane[py * this.width + px];
  }

  /** Bilinear on linear values at pixel centers, as the tiler reads them. */
  read(globalX: number, globalY: number): number {
    const fx = globalX - this.originX - 0.5;
    const fy = globalY - this.originY - 0.5;
    const x0 = Math.floor(fx);
    const y0 = Math.floor(fy);
    const tx = fx - x0;
    const ty = fy - y0;
    if (x0 >= 0 && y0 >= 0 && x0 + 1 < this.width && y0 + 1 < this.height) {
      const index = y0 * this.width + x0;
      const plane = this.plane;
      return (
        plane[index] * (1 - tx) * (1 - ty) +
        plane[index + 1] * tx * (1 - ty) +
        plane[index + this.width] * (1 - tx) * ty +
        plane[index + this.width + 1] * tx * ty
      );
    } else {
      return (
        this.pixel(x0, y0) * (1 - tx) * (1 - ty) +
        this.pixel(x0 + 1, y0) * tx * (1 - ty) +
        this.pixel(x0, y0 + 1) * (1 - tx) * ty +
        this.pixel(x0 + 1, y0 + 1) * tx * ty
      );
    }
  }
}

/** One tile's summed level per pixel from its layers' RGBA bytes and the day's slot levels. */
export function planeOf(
  layers: readonly { layer: number; rgba: Uint8ClampedArray | null }[],
  levels: readonly number[],
): Float32Array | null {
  let plane: Float32Array | null = null;
  for (const { layer, rgba } of layers) {
    if (rgba === null) {
      continue;
    }
    plane ??= new Float32Array(TILE_SIZE * TILE_SIZE);
    for (let channel = 0; channel < 3; channel++) {
      const slot = layer * 3 + channel;
      const level = levels[slot];
      if (level === 0) {
        continue;
      }
      const full = fullScale(slot);
      const scaled = new Float32Array(256);
      for (let byte = 1; byte < 256; byte++) {
        scaled[byte] = dequantize(byte, full) * level;
      }
      for (let pixel = 0; pixel < TILE_SIZE * TILE_SIZE; pixel++) {
        plane[pixel] += scaled[rgba[pixel * 4 + channel]];
      }
    }
  }
  return plane;
}

const FAN_TURNS = [
  0,
  (FAN_DEGREES * Math.PI) / 180,
  (-FAN_DEGREES * Math.PI) / 180,
];

/** Each tap's three fan reads as meters east and south of the sample, toward where the wind comes from. */
export function upwindOffsets(wind: Wind): Float64Array {
  const bearing = (wind.fromDeg * Math.PI) / 180;
  const offsets = new Float64Array(TAP_METERS.length * FAN_TURNS.length * 2);
  let slot = 0;
  for (const meters of TAP_METERS) {
    for (const turn of FAN_TURNS) {
      offsets[slot++] = Math.sin(bearing + turn) * meters;
      offsets[slot++] = -Math.cos(bearing + turn) * meters;
    }
  }
  return offsets;
}

/** An edge's windy byte: each sample's core less what the wind takes, plus what it brings. */
export function windyByte(
  mosaic: Mosaic,
  xs: Float64Array,
  ys: Float64Array,
  wind: Wind,
  metersToPixels: number,
  offsets: Float64Array = upwindOffsets(wind),
): number {
  const tail = tailWeight(wind.speed);
  const fans = FAN_TURNS.length;
  let sum = 0;
  for (let sample = 0; sample < xs.length; sample++) {
    const sampleX = xs[sample];
    const sampleY = ys[sample];
    let value = mosaic.read(sampleX, sampleY);
    if (tail > 0) {
      let gathered = 0;
      for (let tap = 0; tap < TAP_METERS.length; tap++) {
        let fanned = 0;
        for (let turn = 0; turn < fans; turn++) {
          const slot = (tap * fans + turn) * 2;
          fanned += mosaic.read(
            sampleX + offsets[slot] * metersToPixels,
            sampleY + offsets[slot + 1] * metersToPixels,
          );
        }
        gathered += (TAP_WEIGHTS[tap] * fanned) / fans;
      }
      value = value * (1 - CARRIED * tail) + gathered * tail;
    }
    sum += value;
  }
  const mean = sum / xs.length;
  return Math.round(255 * Math.min(1, mean / DISPLAY_FULL));
}

/** The winds to keep a row for, and each hour's row (-1: the core, for calm air or no forecast). */
export function windRowsFor(winds: readonly (Wind | null)[]): {
  winds: Wind[];
  hourRow: number[];
} {
  const kept: Wind[] = [];
  const hourRow = winds.map((wind) => {
    if (wind === null || tailWeight(wind.speed) === 0) {
      return -1;
    } else {
      const same = kept.findIndex(
        (other) =>
          other.fromDeg === wind.fromDeg &&
          tailWeight(other.speed) === tailWeight(wind.speed),
      );
      if (same >= 0) {
        return same;
      } else {
        kept.push(wind);
        return kept.length - 1;
      }
    }
  });
  return { winds: kept, hourRow };
}

/** The planner's baseline weights: every back-off factor at 0, as its `scaled(0)`. */
export function baselineWeights(weights: RouteWeights): RouteWeights {
  const switches: readonly string[] = [...GATE_KEYS, ...INTERNAL_FLAGS];
  const baseline: Record<string, number | boolean> = { ...weights };
  for (const key of Object.keys(weights)) {
    if (!switches.includes(key) && !FIXED_FACTORS.has(key as FactorKey)) {
      baseline[key] = 0;
    }
  }
  return baseline as unknown as RouteWeights;
}

/** The planes kept between plans, keyed by city, the day's levels and the tile. */
export class PlaneCache {
  private readonly planes = new Map<string, Float32Array | null>();
  /** Tile layers loaded so far, not answered from the kept planes. */
  fetched = 0;
  /** Planes kept: at least the last plan's whole tile set, so a long walk does not evict its own. */
  capacity = PLANE_CACHE;

  /** The tile's summed plane, kept or loaded. */
  async get(
    prefix: string,
    tileX: number,
    tileY: number,
    layers: readonly number[],
    levels: readonly number[],
    load: TileLoader,
  ): Promise<Float32Array | null> {
    const key = `${prefix}|${tileX}/${tileY}`;
    const kept = this.planes.get(key);
    if (kept !== undefined) {
      this.planes.delete(key);
      this.planes.set(key, kept);
      return kept;
    } else {
      const read = await Promise.all(
        layers.map(async (layer) => ({
          layer,
          rgba: await load(layer, tileX, tileY),
        })),
      );
      this.fetched += layers.length;
      const plane = planeOf(read, levels);
      this.planes.set(key, plane);
      while (this.planes.size > this.capacity) {
        const oldest = this.planes.keys().next().value;
        if (oldest === undefined) {
          break;
        }
        this.planes.delete(oldest);
      }
      return plane;
    }
  }
}

/**
 * The wind rows with each edge in `near` recomputed: on the core row, or on `base` (rows for the
 * same winds already holding other edges).
 */
export async function windRows(input: {
  graph: RoutingGraph;
  field: PollenField;
  near: Uint8Array;
  winds: readonly Wind[];
  cityId: string;
  load: TileLoader;
  planes: PlaneCache;
  base?: readonly Uint8Array[];
}): Promise<{ rows: Uint8Array[]; computeMs: number }> {
  const { graph, field, near, winds, cityId, load, planes, base } = input;
  const sampled: {
    edge: number;
    xs: Float64Array;
    ys: Float64Array;
    scale: number;
  }[] = [];
  const tiles = new Set<string>();
  for (let edge = 0; edge < graph.edgeCount; edge++) {
    if (near[edge] === 0) {
      continue;
    }
    const path = edgePath(graph, edge);
    const { xs, ys } = edgeSamples(path.lngs, path.lats);
    const scale = pixelsPerMeter(path.lats[0]);
    sampled.push({ edge, xs, ys, scale });
    const reach = TILE_REACH_METERS * scale + 1;
    let minX = Number.POSITIVE_INFINITY;
    let maxX = Number.NEGATIVE_INFINITY;
    let minY = Number.POSITIVE_INFINITY;
    let maxY = Number.NEGATIVE_INFINITY;
    for (let sample = 0; sample < xs.length; sample++) {
      minX = Math.min(minX, xs[sample]);
      maxX = Math.max(maxX, xs[sample]);
      minY = Math.min(minY, ys[sample]);
      maxY = Math.max(maxY, ys[sample]);
    }
    for (
      let tileX = Math.floor((minX - reach) / TILE_SIZE);
      tileX <= Math.floor((maxX + reach) / TILE_SIZE);
      tileX++
    ) {
      for (
        let tileY = Math.floor((minY - reach) / TILE_SIZE);
        tileY <= Math.floor((maxY + reach) / TILE_SIZE);
        tileY++
      ) {
        tiles.add(`${tileX}/${tileY}`);
      }
    }
  }
  const prefix = `${cityId}|${field.levels.join(",")}`;
  planes.capacity = Math.max(PLANE_CACHE, tiles.size);
  const read = new Map<string, Float32Array | null>();
  const queue = [...tiles];
  // A few tiles at a time, so a long walk does not put every tile and layer on the wire at once.
  const loadNext = async (): Promise<void> => {
    for (let tile = queue.pop(); tile !== undefined; tile = queue.pop()) {
      const [tileX, tileY] = tile.split("/").map(Number);
      read.set(
        tile,
        await planes.get(
          prefix,
          tileX,
          tileY,
          field.layers,
          field.levels,
          load,
        ),
      );
    }
  };
  await Promise.all(Array.from({ length: TILES_AT_ONCE }, loadNext));
  const started = performance.now();
  const mosaic = new Mosaic(read);
  const rows = winds.map((wind, index) => {
    const row = (base?.[index] ?? field.row).slice();
    const offsets = upwindOffsets(wind);
    for (const { edge, xs, ys, scale } of sampled) {
      row[edge] = windyByte(mosaic, xs, ys, wind, scale, offsets);
    }
    return row;
  });
  return { rows, computeMs: performance.now() - started };
}

/** What a wind plan did, for the plan log. */
export interface WindStats {
  /** Edges given windy values. */
  nearEdges: number;
  /** Tile layers read this plan, not answered from the kept planes. */
  tilesFetched: number;
  /** Sampling the edges and computing the windy values, after the tiles are in. */
  windMs: number;
  /** Plans run on a wind field. */
  plans: number;
}

/** What the last wind plan kept, so the next minute's plan for the same walk skips its searches. */
export interface WindKeep {
  /** City, both ends, weights, departure hour and winds: what the near set depends on. */
  key: string;
  /** The day's field the rows were built on. */
  field: PollenField;
  /** Edges carrying windy values. */
  near: Uint8Array;
  /** Whether near was already widened once. */
  grown: boolean;
  /** The rows and the hour each reads. */
  wind: PollenWind;
  /** The city the walk is in. */
  cityId: string;
  /** The edges the walk starts and ends on. */
  ends: readonly number[];
}

/** What `planWithWind` needs from the engine and the page. */
export interface WindPlanInput {
  /** The city's graph. */
  graph: RoutingGraph;
  /** The day's core field. */
  field: PollenField;
  /** The city, for the reuse key and the plane cache. */
  cityId: string;
  /** Where the walk starts. */
  start: Snap;
  /** Where the walk ends. */
  dest: Snap;
  /** The lens's weights. */
  weights: RouteWeights;
  /** The departure instant. */
  departMs: number;
  /** The departure hour's wind and the next two's. */
  winds: readonly (Wind | null)[];
  /** Loads one z14 pollen-field tile layer. */
  load: TileLoader;
  /** Planes kept between plans. */
  planes: PlaneCache;
  /** What the last wind plan kept, or null. */
  kept: WindKeep | null;
  /** One search on the field as installed. */
  search: (weights: RouteWeights) => RouteResult | null;
  /** A full plan on the field as installed. */
  plan: () => Promise<Plan>;
  /** Puts wind rows on the field, or takes them off with null. */
  install: (wind: PollenWind | null) => void;
  /** Draws the first route while the rest runs. */
  preview: (result: RouteResult) => void;
  /** Whether a newer plan has overtaken this one. */
  superseded: () => Promise<boolean>;
}

/** Whether a plan request should lean its pollen with the wind at all. */
export function windApplies(
  field: PollenField | null,
  weights: RouteWeights,
  winds: readonly (Wind | null)[] | undefined,
): boolean {
  return (
    field !== null &&
    weights.pollen > 0 &&
    (winds ?? []).some((wind) => wind !== null && tailWeight(wind.speed) > 0)
  );
}

function snapKey(snap: Snap): string {
  return `${snap.edge}@${snap.metersFromA}`;
}

// Sorted, so two equal weight sets give one key whatever order their keys were written in.
function weightsKey(weights: RouteWeights): string {
  return JSON.stringify(
    Object.entries(weights).sort(([left], [right]) =>
      left < right ? -1 : left > right ? 1 : 0,
    ),
  );
}

function leavesNear(
  graph: RoutingGraph,
  plan: Plan,
  near: Uint8Array,
): boolean {
  return plan.routes.some(({ result }) =>
    result.steps.some(
      (step) => isOpenWalk(graph, step.edge) && near[step.edge] === 0,
    ),
  );
}

const SUPERSEDED: Plan = {
  routes: [],
  bestByFactor: {},
  searches: 0,
  superseded: true,
};

/**
 * Plans on the wind-leaned field: first routes on the core, the edges near them recomputed for
 * each hour's wind, a plan on that, and one wider look if a card strays outside. A tile that
 * fails to load leaves the plan on the core; a newer plan stops it between steps.
 */
export async function planWithWind(
  input: WindPlanInput,
): Promise<{ plan: Plan; keep: WindKeep | null; stats: WindStats }> {
  const { graph, field, weights, departMs } = input;
  const { winds, hourRow } = windRowsFor(input.winds);
  const departHour = Math.floor(departMs / HOUR_MS);
  const key = [
    input.cityId,
    snapKey(input.start),
    snapKey(input.dest),
    weightsKey(weights),
    departHour,
    JSON.stringify(input.winds),
  ].join("|");
  const ends = [input.start.edge, input.dest.edge];
  const stats: WindStats = {
    nearEdges: 0,
    tilesFetched: 0,
    windMs: 0,
    plans: 0,
  };
  const fetchedBefore = input.planes.fetched;
  const build = async (
    near: Uint8Array,
    base?: readonly Uint8Array[],
  ): Promise<PollenWind> => {
    const { rows, computeMs } = await windRows({
      graph,
      field,
      near,
      winds,
      cityId: input.cityId,
      load: input.load,
      planes: input.planes,
      base,
    });
    stats.windMs += computeMs;
    return { rows, hourRow, departMs };
  };
  const stop = (): { plan: Plan; keep: WindKeep | null; stats: WindStats } => {
    input.install(null);
    return { plan: SUPERSEDED, keep: null, stats };
  };

  let near: Uint8Array;
  let wind: PollenWind;
  let grown: boolean;
  try {
    if (input.kept?.key === key && input.kept.field === field) {
      ({ near, grown } = input.kept);
      // Same hour, but the departure minute moves with every re-plan.
      wind = { ...input.kept.wind, departMs };
    } else {
      input.install(null);
      const full = input.search(weights);
      if (full) {
        input.preview(full);
      }
      const baseline = input.search(baselineWeights(weights));
      if (await input.superseded()) {
        return stop();
      }
      near = new Uint8Array(graph.edgeCount);
      markNear(graph, walkNodes(graph, [full, baseline]), NEAR_METERS, near);
      wind = await build(near);
      grown = false;
      if (await input.superseded()) {
        return stop();
      }
    }
  } catch (error) {
    console.warn("pollen wind unavailable, routing on the core:", error);
    input.install(null);
    stats.plans += 1;
    return { plan: await input.plan(), keep: null, stats };
  }
  input.install(wind);
  stats.plans += 1;
  let plan = await input.plan();
  if (!plan.superseded && !grown && leavesNear(graph, plan, near)) {
    const wider = near.slice();
    markNear(
      graph,
      walkNodes(
        graph,
        plan.routes.map(({ result }) => result),
      ),
      NEAR_METERS,
      wider,
    );
    const added = wider.map((flag, edge) => flag & (near[edge] ^ 1));
    let widened: PollenWind | null = null;
    try {
      widened = await build(added, wind.rows);
    } catch (error) {
      console.warn("pollen wind unavailable for the wider look:", error);
    }
    if (await input.superseded()) {
      return stop();
    } else if (widened !== null) {
      near = wider;
      wind = widened;
      grown = true;
      input.install(wind);
      stats.plans += 1;
      plan = await input.plan();
    }
  }
  stats.nearEdges = near.reduce((count, flag) => count + flag, 0);
  stats.tilesFetched = input.planes.fetched - fetchedBefore;
  return {
    plan,
    keep: { key, field, near, grown, wind, cityId: input.cityId, ends },
    stats,
  };
}

/** A z14 pollen-field tile's bytes, fetched and decoded untouched in a worker; null for a 404. */
export async function fetchFieldTile(
  fetchTile: (path: string) => Promise<Response>,
  layer: number,
  tileX: number,
  tileY: number,
): Promise<Uint8ClampedArray | null> {
  const path = `tiles/pollen-field/${layer}/${ZOOM}/${tileX}/${tileY}.webp`;
  const response = await fetchTile(path);
  if (response.status === 404) {
    return null;
  } else if (!response.ok) {
    throw new Error(`${path}: ${response.status}`);
  }
  const bitmap = await createImageBitmap(await response.blob(), {
    premultiplyAlpha: "none",
    colorSpaceConversion: "none",
  });
  const canvas = new OffscreenCanvas(TILE_SIZE, TILE_SIZE);
  const context = canvas.getContext("2d");
  if (context === null) {
    throw new Error("no 2d context for a pollen tile");
  }
  context.drawImage(bitmap, 0, 0);
  bitmap.close();
  return context.getImageData(0, 0, TILE_SIZE, TILE_SIZE).data;
}
