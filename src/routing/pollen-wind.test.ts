import { expect, spyOn, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { CARRIED, FAN_DEGREES, TAP_METERS, TAP_WEIGHTS } from "../pollen/tail";
import type { Wind } from "../pollen/wind";
import { type Plan, planRoutes } from "./alternatives";
import { minMultiplier } from "./cost";
import { TUNNEL_FLAG } from "./graph";
import { PollenField } from "./pollen";
import {
  buildGraph,
  type EdgeSpec,
  KIND_RIDE,
  type NodeSpec,
  noPref,
  snapAtNode,
} from "./pollen.fixture";
import {
  Mosaic,
  markNear,
  PlaneCache,
  pixelX,
  pixelY,
  planWithWind,
  type TileLoader,
  type WindPlanInput,
  walkNodes,
  windApplies,
  windRows,
  windRowsFor,
  windyByte,
} from "./pollen-wind";
import { findRoute, type RouteResult } from "./search";

const METER = 1 / 111_320;
const TILE = 256;
const WORLD = TILE * 2 ** 14;
const PER_METER = WORLD / 40_075_016.686; // pixels per meter at the equator
const EAST: Wind = { fromDeg: 90, speed: 6 };
const WEST: Wind = { fromDeg: 270, speed: 6 };
const NORTH: Wind = { fromDeg: 0, speed: 6 };
const SOUTH: Wind = { fromDeg: 180, speed: 6 };
const CALM: Wind = { fromDeg: 0, speed: 0.5 };

function lngOf(px: number): number {
  return (px / WORLD) * 360 - 180;
}

function latOf(py: number): number {
  const mercator = Math.PI * (1 - (2 * py) / WORLD);
  return (Math.atan(Math.sinh(mercator)) * 180) / Math.PI;
}

// A mosaic whose tiles around the origin hold `value(lat, lng)` at each pixel center.
function mosaicOf(value: (lat: number, lng: number) => number): Mosaic {
  const planes = new Map<string, Float32Array | null>();
  const centerX = Math.floor(pixelX(0) / TILE);
  const centerY = Math.floor(pixelY(0) / TILE);
  for (let tileX = centerX - 2; tileX <= centerX + 2; tileX++) {
    for (let tileY = centerY - 2; tileY <= centerY + 2; tileY++) {
      const plane = new Float32Array(TILE * TILE);
      for (let row = 0; row < TILE; row++) {
        for (let col = 0; col < TILE; col++) {
          plane[row * TILE + col] = value(
            latOf(tileY * TILE + row + 0.5),
            lngOf(tileX * TILE + col + 0.5),
          );
        }
      }
      planes.set(`${tileX}/${tileY}`, plane);
    }
  }
  return new Mosaic(planes);
}

// Layer 0's red channel at full where `inside(lat, lng)`, as a tile loader.
function loaderOf(inside: (lat: number, lng: number) => boolean): TileLoader {
  return async (layer, tileX, tileY) => {
    const rgba = new Uint8ClampedArray(TILE * TILE * 4);
    if (layer === 0) {
      for (let row = 0; row < TILE; row++) {
        for (let col = 0; col < TILE; col++) {
          if (
            inside(
              latOf(tileY * TILE + row + 0.5),
              lngOf(tileX * TILE + col + 0.5),
            )
          ) {
            rgba[(row * TILE + col) * 4] = 255;
          }
        }
      }
    }
    return rgba;
  };
}

// A north-south street 200 m long at x = 0, sampled at its middle.
const STREET_X = new Float64Array([pixelX(0)]);
const STREET_Y = new Float64Array([pixelY(0)]);

test("a uniform field gives every edge its core value at any wind", () => {
  const mosaic = mosaicOf(() => 0.4);
  const calm = windyByte(mosaic, STREET_X, STREET_Y, CALM, PER_METER);
  expect(calm).toBe(204);
  for (const wind of [EAST, WEST, NORTH, { fromDeg: 33, speed: 3 }]) {
    expect(windyByte(mosaic, STREET_X, STREET_Y, wind, PER_METER)).toBe(calm);
  }
});

test("calm air is the mean of the core along the edge, as the tiler's rows", () => {
  const mosaic = mosaicOf((_lat, lng) => Math.max(0, 0.3 + lng * 100));
  const xs = Float64Array.from([0, 1, 2, 3], (step) =>
    pixelX(step * 5 * METER),
  );
  const ys = Float64Array.from([0, 1, 2, 3], () => pixelY(0));
  let sum = 0;
  for (let sample = 0; sample < xs.length; sample++) {
    sum += mosaic.read(xs[sample], ys[sample]);
  }
  const expected = Math.round(255 * Math.min(1, sum / xs.length / 0.5));
  expect(windyByte(mosaic, xs, ys, CALM, PER_METER)).toBe(expected);
});

test("pollen east of a street reaches it on an east wind, and the formula holds by hand", () => {
  // A band of trees 50 to 80 m east of the street.
  const band = (_lat: number, lng: number): number =>
    lng >= 50 * METER && lng <= 80 * METER ? 1 : 0;
  const mosaic = mosaicOf(band);
  const calm = windyByte(mosaic, STREET_X, STREET_Y, CALM, PER_METER);
  const east = windyByte(mosaic, STREET_X, STREET_Y, EAST, PER_METER);
  const west = windyByte(mosaic, STREET_X, STREET_Y, WEST, PER_METER);
  expect(east).toBeGreaterThan(calm);
  expect(west).toBeLessThanOrEqual(calm);
  // By hand: the core is 0 here, so the value is what the 60 m tap's fan gathers (75 m reaches
  // past the band at 20 degrees; only taps whose three reads land in 50..80 m count).
  let gathered = 0;
  for (let tap = 0; tap < TAP_METERS.length; tap++) {
    let fanned = 0;
    for (const turn of [0, FAN_DEGREES, -FAN_DEGREES]) {
      const east = TAP_METERS[tap] * Math.cos((turn * Math.PI) / 180);
      const north = TAP_METERS[tap] * Math.sin((turn * Math.PI) / 180);
      fanned += mosaic.read(
        STREET_X[0] + east * PER_METER,
        STREET_Y[0] - north * PER_METER,
      );
    }
    gathered += (TAP_WEIGHTS[tap] * fanned) / 3;
  }
  const core = mosaic.read(STREET_X[0], STREET_Y[0]);
  const byHand = core * (1 - CARRIED) + gathered;
  expect(east).toBe(Math.round(255 * Math.min(1, byHand / 0.5)));
});

test("the shader builds its taps from the router's table", () => {
  const shader = readFileSync(
    join(import.meta.dirname, "..", "tiles", "pollen.ts"),
    "utf8",
  );
  expect(shader).toContain('from "../pollen/tail"');
  expect(shader).not.toContain("17.5");
  expect(CARRIED).toBeCloseTo(0.876, 3);
});

// Nodes every 100 m east from the origin, and a loop that reaches 100 m north of node 0 by 900 m.
function lineGraph(): ReturnType<typeof buildGraph> {
  const nodes: NodeSpec[] = [];
  for (let step = 0; step <= 30; step++) {
    nodes.push({ lat: 0, lng: step * 100 * METER });
  }
  const edges: EdgeSpec[] = [];
  for (let step = 0; step < 30; step++) {
    edges.push({ a: step, b: step + 1 });
  }
  // 31: 400 m east and 100 m north; 32: 100 m north of node 0; 33 beyond it; 34 a ride's far end.
  nodes.push({ lat: 100 * METER, lng: 400 * METER });
  nodes.push({ lat: 100 * METER, lng: 0 });
  nodes.push({ lat: 100 * METER, lng: -100 * METER });
  nodes.push({ lat: -300 * METER, lng: 0 });
  nodes.push({ lat: -300 * METER, lng: 100 * METER });
  edges.push({ a: 4, b: 31 }); // 30
  edges.push({ a: 31, b: 32 }); // 31
  edges.push({ a: 32, b: 33 }); // 32
  edges.push({ a: 0, b: 34, kind: KIND_RIDE, duration: 60 }); // 33
  edges.push({ a: 34, b: 35 }); // 34
  edges.push({ a: 1, b: 2, flags: TUNNEL_FLAG }); // 35
  return buildGraph(nodes, edges);
}

test("near is walking-network distance, and rides and tunnels carry no wind", () => {
  const graph = lineGraph();
  const near = new Uint8Array(graph.edgeCount);
  markNear(graph, [0], 600, near);
  expect(near[4]).toBe(1); // 400 to 500 m
  expect(near[5]).toBe(1); // its near end 500 m away
  expect(near[7]).toBe(0); // 700 m away
  expect(near[32]).toBe(0); // 100 m away as the crow flies, 900 m by the network
  expect(near[34]).toBe(0); // only a ride reaches it
  expect(near[33]).toBe(0); // the ride itself
  expect(near[35]).toBe(0); // a tunnel
  const ride = { steps: [{ edge: 33 }] } as unknown as RouteResult;
  expect(walkNodes(graph, [ride]).size).toBe(0);
});

test("hours with the same wind share a row; calm and unknown hours read the core", () => {
  expect(windRowsFor([EAST, EAST, null])).toEqual({
    winds: [EAST],
    hourRow: [0, 0, -1],
  });
  expect(windRowsFor([CALM, WEST, EAST]).hourRow).toEqual([-1, 0, 1]);
  const field = new PollenField(Uint8Array.from([10]));
  field.wind = {
    rows: [Uint8Array.from([200])],
    hourRow: [-1, 0, 0],
    departMs: Date.parse("2027-05-08T12:40:00Z"),
  };
  expect(field.attrAt(0, 0)).toBe(10 / 255);
  // Twenty minutes in, the walk is in the next hour and its wind.
  expect(field.attrAt(0, 20 * 60 + 1)).toBe(200 / 255);
  expect(field.attrAt(0, 5 * 3600)).toBe(200 / 255);
});

test("no wind, calm air or no pollen weight leaves the plan on the core", () => {
  const field = new PollenField(Uint8Array.from([0]));
  const priced = noPref({ pollen: 5 });
  expect(windApplies(field, priced, [EAST, null, null])).toBe(true);
  expect(windApplies(field, priced, undefined)).toBe(false);
  expect(windApplies(field, priced, [null, CALM, null])).toBe(false);
  expect(windApplies(field, noPref(), [EAST, EAST, EAST])).toBe(false);
  expect(windApplies(null, priced, [EAST, EAST, EAST])).toBe(false);
});

// Two ways from 0 to 3: a short one 200 m north, a long one 320 m south, with a band of trees
// 60 m beyond each.
const UPPER = 200;
const LOWER = -320;
function fork() {
  const graph = buildGraph(
    [
      { lat: 0, lng: 0 },
      { lat: UPPER * METER, lng: 100 * METER },
      { lat: UPPER * METER, lng: 500 * METER },
      { lat: 0, lng: 600 * METER },
      { lat: LOWER * METER, lng: 100 * METER },
      { lat: LOWER * METER, lng: 500 * METER },
      { lat: 0, lng: -50 * METER },
      { lat: 0, lng: 650 * METER },
    ],
    [
      { a: 6, b: 0 },
      { a: 0, b: 1 },
      { a: 1, b: 2 },
      { a: 2, b: 3 },
      { a: 0, b: 4 },
      { a: 4, b: 5 },
      { a: 5, b: 3 },
      { a: 3, b: 7 },
    ],
  );
  const bands = loaderOf((lat, lng) => {
    const north = lat / METER;
    const east = lng / METER;
    const along = east >= 50 && east <= 550;
    return (
      along &&
      (Math.abs(north - (UPPER + 60)) <= 15 ||
        Math.abs(north - (LOWER - 60)) <= 15)
    );
  });
  const levels = Array.from({ length: 12 }, (_, slot) => (slot === 0 ? 1 : 0));
  const field = new PollenField(new Uint8Array(graph.edgeCount), levels, [0]);
  graph.pollen = field;
  return {
    graph,
    field,
    start: snapAtNode(graph, 0, 0),
    dest: snapAtNode(graph, 3, 7),
    load: bands,
  };
}

function inputFor(
  setup: ReturnType<typeof fork>,
  winds: (Wind | null)[],
  over: Partial<WindPlanInput> = {},
): WindPlanInput & { searches: number; plans: number } {
  const { graph, field, start, dest, load } = setup;
  const weights = noPref({ pollen: 5 });
  const counted = {
    graph,
    field,
    cityId: "test",
    start,
    dest,
    weights,
    departMs: Date.parse("2027-05-08T12:00:00Z"),
    winds,
    load,
    planes: new PlaneCache(),
    kept: null,
    searches: 0,
    plans: 0,
    search: (candidate: typeof weights) => {
      counted.searches += 1;
      return findRoute(graph, start, dest, candidate);
    },
    plan: (): Promise<Plan> => {
      counted.plans += 1;
      return planRoutes({
        weights,
        search: (candidate) => findRoute(graph, start, dest, candidate),
        minMultiplier: (candidate) => minMultiplier(graph, candidate),
      });
    },
    install: (wind: PollenField["wind"]) => {
      field.wind = wind;
    },
    preview: () => {},
    superseded: async () => false,
    ...over,
  };
  return counted;
}

// The full-weight route on the field the plan left: the lens's own first choice, whatever the card order.
function takesUpper(setup: ReturnType<typeof fork>): boolean {
  const route = findRoute(
    setup.graph,
    setup.start,
    setup.dest,
    noPref({ pollen: 5 }),
  );
  return (route?.steps ?? []).some((step) => step.edge === 2);
}

test("the wind turns a fork away from the side it blows pollen onto", async () => {
  const setup = fork();
  await planWithWind(inputFor(setup, [CALM, null, null]));
  expect(takesUpper(setup)).toBe(true);
  await planWithWind(inputFor(setup, [NORTH, NORTH, NORTH]));
  expect(takesUpper(setup)).toBe(false);
  await planWithWind(inputFor(setup, [SOUTH, SOUTH, SOUTH]));
  expect(takesUpper(setup)).toBe(true);
  expect(setup.field.attrAt(5, 0)).toBeGreaterThan(0);
  expect(setup.field.attrAt(2, 0)).toBe(0);
});

test("a wind that turns at the hour flips the fork only once the walk reaches that hour", async () => {
  const setup = fork();
  // Departing a minute before the hour, every edge is walked in the next hour's wind.
  await planWithWind(
    inputFor(setup, [SOUTH, NORTH, NORTH], {
      departMs: Date.parse("2027-05-08T12:59:00Z"),
    }),
  );
  expect(takesUpper(setup)).toBe(false);
  await planWithWind(
    inputFor(setup, [SOUTH, NORTH, NORTH], {
      departMs: Date.parse("2027-05-08T12:00:00Z"),
    }),
  );
  expect(takesUpper(setup)).toBe(true);
});

test("the same walk at the same hour reuses its near set; a change asks again", async () => {
  const setup = fork();
  const first = inputFor(setup, [NORTH, NORTH, NORTH]);
  const done = await planWithWind(first);
  expect(first.searches).toBe(2);
  const again = inputFor(setup, [NORTH, NORTH, NORTH], { kept: done.keep });
  await planWithWind(again);
  expect(again.searches).toBe(0);
  const moved = inputFor(setup, [NORTH, NORTH, NORTH], {
    kept: done.keep,
    start: snapAtNode(setup.graph, 6, 0),
  });
  await planWithWind(moved);
  expect(moved.searches).toBe(2);
  const nextHour = inputFor(setup, [NORTH, NORTH, NORTH], {
    kept: done.keep,
    departMs: Date.parse("2027-05-08T13:00:00Z"),
  });
  await planWithWind(nextHour);
  expect(nextHour.searches).toBe(2);
  const toggled = inputFor(setup, [NORTH, NORTH, NORTH], {
    kept: done.keep,
    field: new PollenField(
      new Uint8Array(setup.graph.edgeCount),
      setup.field.levels,
      setup.field.layers,
    ),
  });
  await planWithWind(toggled);
  expect(toggled.searches).toBe(2);
});

test("a reused plan counts the hours from this plan's departure", async () => {
  const setup = fork();
  const done = await planWithWind(inputFor(setup, [NORTH, NORTH, NORTH]));
  const later = Date.parse("2027-05-08T12:40:00Z");
  const again = await planWithWind(
    inputFor(setup, [NORTH, NORTH, NORTH], {
      kept: done.keep,
      departMs: later,
    }),
  );
  expect(setup.field.wind?.departMs).toBe(later);
  expect(again.keep?.wind.departMs).toBe(later);
});

test("changed weights ask again instead of reusing the near set", async () => {
  const setup = fork();
  const done = await planWithWind(inputFor(setup, [NORTH, NORTH, NORTH]));
  const reordered = Object.fromEntries(
    Object.entries(noPref({ pollen: 5 })).reverse(),
  ) as unknown as ReturnType<typeof noPref>;
  const same = inputFor(setup, [NORTH, NORTH, NORTH], {
    kept: done.keep,
    weights: reordered,
  });
  await planWithWind(same);
  expect(same.searches).toBe(0);
  const hilly = inputFor(setup, [NORTH, NORTH, NORTH], {
    kept: done.keep,
    weights: noPref({ pollen: 5, hill: 2 }),
  });
  await planWithWind(hilly);
  expect(hilly.searches).toBe(2);
});

test("a newer plan stops the wind work before it plans", async () => {
  const setup = fork();
  const input = inputFor(setup, [NORTH, NORTH, NORTH], {
    superseded: async () => true,
  });
  const result = await planWithWind(input);
  expect(result.plan.superseded).toBe(true);
  expect(input.plans).toBe(0);
  expect(result.keep).toBeNull();
  expect(setup.field.wind).toBeNull();
});

test("a card outside the near set widens it once, and never a third plan", async () => {
  const graph = lineGraph();
  const field = new PollenField(new Uint8Array(graph.edgeCount));
  const routeOn = (edge: number) =>
    ({ steps: [{ edge }] }) as unknown as RouteResult;
  const cards = [routeOn(15), routeOn(28)];
  let plans = 0;
  const result = await planWithWind({
    graph,
    field,
    cityId: "test",
    start: snapAtNode(graph, 0, 0),
    dest: snapAtNode(graph, 1, 0),
    weights: noPref({ pollen: 5 }),
    departMs: 0,
    winds: [EAST, EAST, EAST],
    load: async () => null,
    planes: new PlaneCache(),
    kept: null,
    search: () => routeOn(0),
    plan: async () => {
      const card = cards[Math.min(plans, cards.length - 1)];
      plans += 1;
      return {
        routes: [{ result: card, scenicScore: 0, colorFactor: null }],
        bestByFactor: {},
        searches: 1,
        superseded: false,
      };
    },
    install: (wind) => {
      field.wind = wind;
    },
    preview: () => {},
    superseded: async () => false,
  });
  expect(plans).toBe(2);
  expect(result.stats.plans).toBe(2);
});

test("widening recomputes only the added edges and lands on the same rows", async () => {
  const { graph, field, load } = fork();
  const all = new Uint8Array(graph.edgeCount).fill(1);
  const first = all.map((_, edge) => (edge < 4 ? 1 : 0));
  const added = all.map((_, edge) => (edge < 4 ? 0 : 1));
  const common = { graph, field, winds: [EAST, NORTH], cityId: "test", load };
  const whole = await windRows({
    ...common,
    near: all,
    planes: new PlaneCache(),
  });
  const planes = new PlaneCache();
  const part = await windRows({ ...common, near: first, planes });
  const grown = await windRows({
    ...common,
    near: added,
    planes,
    base: part.rows,
  });
  expect(grown.rows).toEqual(whole.rows);
  expect(part.rows).not.toEqual(whole.rows);
});

test("a tile failing on the wider look keeps the first near set, unwidened", async () => {
  const graph = lineGraph();
  const field = new PollenField(new Uint8Array(graph.edgeCount));
  const routeOn = (edge: number) =>
    ({ steps: [{ edge }] }) as unknown as RouteResult;
  class FailingLater extends PlaneCache {
    fail = false;
    override get(...args: Parameters<PlaneCache["get"]>) {
      return this.fail
        ? Promise.reject(new Error("offline"))
        : super.get(...args);
    }
  }
  const planes = new FailingLater();
  const warn = spyOn(console, "warn").mockImplementation(() => {});
  let plans = 0;
  const result = await planWithWind({
    graph,
    field,
    cityId: "test",
    start: snapAtNode(graph, 0, 0),
    dest: snapAtNode(graph, 1, 0),
    weights: noPref({ pollen: 5 }),
    departMs: 0,
    winds: [EAST, EAST, EAST],
    load: async () => null,
    planes,
    kept: null,
    search: () => routeOn(0),
    plan: async () => {
      plans += 1;
      planes.fail = true;
      return {
        routes: [{ result: routeOn(28), scenicScore: 0, colorFactor: null }],
        bestByFactor: {},
        searches: 1,
        superseded: false,
      };
    },
    install: (wind) => {
      field.wind = wind;
    },
    preview: () => {},
    superseded: async () => false,
  });
  expect(warn).toHaveBeenCalledTimes(1);
  warn.mockRestore();
  expect(plans).toBe(1);
  expect(result.keep?.grown).toBe(false);
  expect(result.keep?.near[28]).toBe(0);
});

test("a tile that fails to load leaves the core and warns once", async () => {
  const setup = fork();
  const warn = spyOn(console, "warn").mockImplementation(() => {});
  const installed: (PollenField["wind"] | undefined)[] = [];
  const input = inputFor(setup, [NORTH, NORTH, NORTH], {
    load: async () => {
      throw new Error("decode failed");
    },
    install: (wind) => {
      installed.push(wind);
      setup.field.wind = wind;
    },
  });
  const result = await planWithWind(input);
  expect(warn).toHaveBeenCalledTimes(1);
  warn.mockRestore();
  expect(installed.at(-1)).toBeNull();
  expect(result.keep).toBeNull();
  expect(takesUpper(setup)).toBe(true);
});
