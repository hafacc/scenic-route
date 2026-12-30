// Walk-matching cases for the apps: small graphs, fix sequences taken from src/walks/*.test.ts, and
// what the web's tracker, gap filler, history, familiarity decay, joins and glow make of
// them. Every output is computed here.

import {
  decayedWeight,
  FAMILIAR_REACH,
  type FamiliarField,
  FORGOTTEN_WEIGHT,
  familiarByte,
  familiarField,
  WALK_HALF_LIFE_MS,
  type WalkRecord,
} from "../src/routing/familiar";
import {
  edgeDurableKey,
  edgeKind,
  edgeSideLabel,
  NO_SOURCE_ID,
  type RoutingGraph,
} from "../src/routing/graph";
import { buildSnapIndex } from "../src/routing/snap";
import { projectX, projectY } from "../src/tiles/mercator";
import {
  crossed,
  FILL_AFTER_MS,
  MAX_GAP_MS,
  MIN_GAP_METERS_PER_SECOND,
  PLAUSIBLE_DETOUR,
  WalkGaps,
} from "../src/walks/gap";
import { heatLines } from "../src/walks/heat";
import { HEAT_TILE_SIZE, heatAlpha } from "../src/walks/heat-raster";
import { WalkHistory } from "../src/walks/history";
import { joinWalks } from "../src/walks/joins";
import {
  COVER_SHARE,
  type Fix,
  MATCH_METERS,
  MAX_ACCURACY_METERS,
  MAX_WALK_METERS_PER_SECOND,
  MIN_COVER_METERS,
  PASS_MS,
  WalkTracker,
} from "../src/walks/tracker";
import {
  BOWED,
  cornerGraph,
  GRID_NODES,
  gridGraph,
  JOIN_CASES,
  NODES,
  STRAIGHT,
  straightGraph,
  walkGraph,
} from "../src/walks/walks.fixture";

const NOW = Date.UTC(2026, 9, 14);

type LatLng = { lat: number; lng: number };

// One street between two blocks; a loop off the first is too long to be a way round (gap.test.ts).
function bridgedGraph(): RoutingGraph {
  return straightGraph(
    [
      { lat: 0.001, lng: 0.001 },
      { lat: 0.001, lng: 0.003 },
      { lat: 0.001, lng: 0.005 },
      { lat: 0.001, lng: 0.007 },
      { lat: 0.003, lng: 0.001 },
      { lat: 0.003, lng: 0.003 },
    ],
    [
      [0, 1],
      [1, 2],
      [2, 3],
      [0, 4],
      [4, 5],
      [5, 1],
    ],
  );
}

// A street's north and south sides, joined by a crossing at each corner (gap.test.ts).
function sidedGraph(
  extra: LatLng[],
  extraPairs: [number, number][],
): RoutingGraph {
  const graph = straightGraph(
    [
      { lat: 0.00091, lng: 0.001 },
      { lat: 0.00091, lng: 0.003 },
      { lat: 0.00109, lng: 0.003 },
      { lat: 0.00091, lng: 0.005 },
      { lat: 0.00109, lng: 0.005 },
      { lat: 0.00091, lng: 0.007 },
      ...extra,
    ],
    [[0, 1], [2, 4], [1, 3], [1, 2], [3, 4], [3, 5], ...extraPairs],
  );
  graph.edgeSourceId.set([5000, 5000], 1);
  graph.edgeKindSide.set([1 << 3, 3 << 3], 1);
  graph.edgeSourceId.set([NO_SOURCE_ID, NO_SOURCE_ID], 3);
  return graph;
}

function evenGraph(): RoutingGraph {
  return straightGraph(
    [
      { lat: 0.001, lng: 0.001 },
      { lat: 0.001, lng: 0.002 },
      { lat: 0.001, lng: 0.003 },
      { lat: 0.002, lng: 0.004 },
      { lat: 0, lng: 0.004 },
      { lat: 0.001, lng: 0.005 },
      { lat: 0.001, lng: 0.006 },
      { lat: 0.001, lng: 0.007 },
    ],
    [
      [0, 1],
      [1, 2],
      [2, 3],
      [3, 5],
      [2, 4],
      [4, 5],
      [5, 6],
      [6, 7],
    ],
  );
}

function longGraph(): RoutingGraph {
  return straightGraph(
    [
      { lat: 0.001, lng: 0.001 },
      { lat: 0.001, lng: 0.003 },
      { lat: 0.001, lng: 0.0125 },
      { lat: 0.001, lng: 0.0145 },
    ],
    [
      [0, 1],
      [1, 2],
      [2, 3],
    ],
  );
}

const GRAPHS: Readonly<Record<string, () => RoutingGraph>> = {
  walk: walkGraph,
  corner: cornerGraph,
  grid: gridGraph,
  bridged: bridgedGraph,
  sided: () => sidedGraph([], []),
  sidedWayRound: () =>
    sidedGraph(
      [{ lat: 0.0016, lng: 0.004 }],
      [
        [1, 6],
        [6, 3],
      ],
    ),
  even: evenGraph,
  long: longGraph,
};

/** Everything about a graph a matcher reads: quantized nodes, and per edge its ends, length and key. */
function describeGraph(graph: RoutingGraph): unknown {
  return {
    scale: graph.scale,
    originLat: graph.originLat,
    originLng: graph.originLng,
    nodes: Array.from({ length: graph.nodeCount }, (_, node) => [
      graph.nodeQx[node],
      graph.nodeQy[node],
    ]),
    edges: Array.from({ length: graph.edgeCount }, (_, edge) => ({
      a: graph.edgeNodeA[edge],
      b: graph.edgeNodeB[edge],
      kind: edgeKind(graph, edge),
      side: edgeSideLabel(graph, edge),
      sourceId: graph.edgeSourceId[edge],
      ordinal: graph.edgeOrdinal[edge],
      lengthMeters: graph.edgeLength[edge],
      key: edgeDurableKey(graph, edge),
    })),
  };
}

function fix(point: LatLng, over: Partial<Fix> = {}): Fix {
  return { ...point, accuracy: 8, speed: 1.3, at: NOW, ...over };
}

// A point `share` of the way along an edge of the walk graph, nudged `offsetDegrees` north.
function along(edge: number, share: number, offsetDegrees = 0): LatLng {
  const graph = walkGraph();
  const a = NODES[graph.edgeNodeA[edge]];
  const b = NODES[graph.edgeNodeB[edge]];
  return {
    lat: a.lat + share * (b.lat - a.lat) + offsetDegrees,
    lng: a.lng + share * (b.lng - a.lng),
  };
}

function shares(
  edge: number,
  steps: readonly number[],
  stepMs: number,
  over: Partial<Fix> = {},
  offsetDegrees = 0,
  startAt = NOW,
): Fix[] {
  return steps.map((share, step) =>
    fix(along(edge, share, offsetDegrees), {
      at: startAt + step * stepMs,
      ...over,
    }),
  );
}

const METERS_PER_DEGREE = 111_195;

// Fixes every `stepMeters` at 1.3 m/s through the given grid nodes, the corners included.
function stroll(route: readonly number[], stepMeters: number): Fix[] {
  const fixes: Fix[] = [];
  let at = NOW;
  const observe = (point: LatLng): void => {
    fixes.push(fix(point, { at }));
    at += (stepMeters / 1.3) * 1000;
  };
  for (let leg = 0; leg + 1 < route.length; leg++) {
    const a = GRID_NODES[route[leg]];
    const b = GRID_NODES[route[leg + 1]];
    const meters = Math.hypot(b.lat - a.lat, b.lng - a.lng) * METERS_PER_DEGREE;
    for (let step = 0; step * stepMeters < meters; step++) {
      const share = (step * stepMeters) / meters;
      observe({
        lat: a.lat + share * (b.lat - a.lat),
        lng: a.lng + share * (b.lng - a.lng),
      });
    }
  }
  observe(GRID_NODES[route[route.length - 1]]);
  return fixes;
}

// Out from the cross street's west end and back, so the far point is the only reach.
function turnBack(share: number): Fix[] {
  return Array.from({ length: 11 }, (_, step) => {
    const reach = share * (1 - Math.abs(step / 5 - 1));
    return fix(
      { lat: 0.002, lng: 0.001 + reach * 0.001 },
      { at: NOW + step * 30_000 },
    );
  });
}

function linger(point: (step: number) => LatLng): Fix[] {
  return Array.from({ length: 120 }, (_, step) =>
    fix(point(step), { at: NOW + step * 5_000 }),
  );
}

// Halfway along `edge`, `seconds` after NOW, as a fix with no reported speed.
function midway(graph: RoutingGraph, edge: number, seconds: number): Fix {
  const a = graph.edgeNodeA[edge];
  const b = graph.edgeNodeB[edge];
  return {
    lat: ((graph.nodeQy[a] + graph.nodeQy[b]) / 2) * graph.scale,
    lng: ((graph.nodeQx[a] + graph.nodeQx[b]) / 2) * graph.scale,
    accuracy: 8,
    speed: null,
    at: NOW + seconds * 1000,
  };
}

interface Walk {
  name: string;
  graph: string;
  fixes: Fix[];
}

function walks(): Walk[] {
  const bridged = bridgedGraph();
  return [
    {
      name: "a street counts once about half of it is walked",
      graph: "walk",
      fixes: shares(2, [0.1, 0.3, 0.5, 0.7], 15_000),
    },
    {
      name: "11 m off the straight way still lands on it",
      graph: "walk",
      fixes: shares(1, [0.2, 0.5, 0.8], 30_000, {}, -0.0001),
    },
    {
      name: "a sharp walk along a street",
      graph: "walk",
      fixes: shares(0, [0, 0.25, 0.5, 0.75, 1], 60_000),
    },
    {
      name: "a vague fix covers nothing",
      graph: "walk",
      fixes: shares(0, [0, 0.25, 0.5, 0.75, 1], 60_000, { accuracy: 45 }),
    },
    {
      name: "a fast fix covers nothing",
      graph: "walk",
      fixes: shares(0, [0, 0.25, 0.5, 0.75, 1], 60_000, { speed: 9 }),
    },
    {
      name: "a fix 100 m from any street covers nothing",
      graph: "walk",
      fixes: shares(0, [0, 0.25, 0.5, 0.75, 1], 60_000, {}, -0.0009),
    },
    {
      name: "with no reported speed, the pace between fixes rules out a ride",
      graph: "walk",
      fixes: [
        fix(along(0, 0.1), { speed: null }),
        fix(along(0, 0.9), { speed: null, at: NOW + 10_000 }),
        fix(along(0, 0.9), { speed: null, at: NOW + 200_000 }),
      ],
    },
    {
      name: "a street walked, then jittered back onto, counts once per pass",
      graph: "walk",
      fixes: [
        ...shares(0, [0.1, 0.3, 0.5, 0.7, 0.9, 0.2, 0.8], 15_000),
        ...shares(0, [0.1, 0.4, 0.7], 30_000, {}, 0, NOW + PASS_MS + 200_000),
      ],
    },
    {
      name: "crossing an avenue counts the street, not the avenue",
      graph: "grid",
      fixes: stroll([4, 1, 5], 20),
    },
    {
      name: "walking past a side street's end counts the avenue alone",
      graph: "grid",
      fixes: stroll([0, 1, 2, 3], 20),
    },
    {
      name: "a third of a block back and forth",
      graph: "grid",
      fixes: turnBack(0.33),
    },
    {
      name: "over half a block back and forth",
      graph: "grid",
      fixes: turnBack(0.55),
    },
    {
      name: "most of a block back and forth",
      graph: "grid",
      fixes: turnBack(0.9),
    },
    {
      name: "a short block counts with fixes every 20 m",
      graph: "grid",
      fixes: stroll([1, 5, 6, 7], 20),
    },
    {
      name: "a short block counts with fixes every 30 m",
      graph: "grid",
      fixes: stroll([1, 5, 6, 7], 30),
    },
    {
      name: "a stub walked end to end counts",
      graph: "grid",
      fixes: stroll([1, 5, 9], 5),
    },
    {
      name: "the short block walked back",
      graph: "grid",
      fixes: stroll([6, 5], 5),
    },
    {
      name: "jitter along a third of the cross street adds up to nothing",
      graph: "grid",
      fixes: linger((step) => ({
        lat: 0.002 + (step % 3) * 0.00002,
        lng: 0.00135 + (step % 2 === 0 ? 0.00009 : -0.00009),
      })),
    },
    {
      name: "waiting at a corner, wandering up the stub and back",
      graph: "grid",
      fixes: linger((step) => ({
        lat: 0.002 + (step % 2) * 0.000081,
        lng: 0.003,
      })),
    },
    {
      name: "the gap runs from the last fix sharp enough to place",
      graph: "bridged",
      fixes: [
        midway(bridged, 0, 0),
        { ...midway(bridged, 2, 100), accuracy: 45 },
        midway(bridged, 2, 400),
      ],
    },
  ];
}

interface Gap {
  name: string;
  graph: string;
  first: number;
  last: number;
  meters: number;
  metersPerSecond: number;
}

const GAPS: readonly Gap[] = [
  {
    name: "a single connecting street",
    graph: "bridged",
    first: 0,
    last: 2,
    meters: 445,
    metersPerSecond: 1.3,
  },
  {
    name: "both sides of a two-sided street",
    graph: "sided",
    first: 0,
    last: 5,
    meters: 445,
    metersPerSecond: 1.3,
  },
  {
    name: "a plausible parallel way round",
    graph: "sidedWayRound",
    first: 0,
    last: 5,
    meters: 445,
    metersPerSecond: 1.3,
  },
  {
    name: "equally short ways share two stretches",
    graph: "even",
    first: 0,
    last: 7,
    meters: 650,
    metersPerSecond: 1.3,
  },
  {
    name: "a nine-minute gap",
    graph: "long",
    first: 0,
    last: 2,
    meters: 1280,
    metersPerSecond: 1280 / 540,
  },
  {
    name: "an eleven-minute gap",
    graph: "long",
    first: 0,
    last: 2,
    meters: 1280,
    metersPerSecond: 1280 / 660,
  },
  {
    name: "faster than a walk",
    graph: "bridged",
    first: 0,
    last: 2,
    meters: 445,
    metersPerSecond: 10,
  },
  {
    name: "slower than a walk",
    graph: "bridged",
    first: 0,
    last: 2,
    meters: 445,
    metersPerSecond: 0.2,
  },
];

interface HistoryCase {
  name: string;
  // Each sighting in turn: [durable key, epoch ms].
  writes: [number, number][];
}

const HISTORY_CASES: readonly HistoryCase[] = [
  {
    name: "a street walked again a half-life later",
    writes: [
      [42, NOW],
      [42, NOW + WALK_HALF_LIFE_MS],
    ],
  },
  {
    name: "a faded street is dropped on the next write",
    writes: [
      [1, NOW],
      [2, NOW + 10 * WALK_HALF_LIFE_MS],
    ],
  },
  {
    name: "a street four half-lives old is still kept",
    writes: [
      [1, NOW],
      [2, NOW + 4 * WALK_HALF_LIFE_MS],
    ],
  },
  {
    name: "a walk through three streets and back",
    writes: [
      [1, NOW],
      [2, NOW + 60_000],
      [3, NOW + 120_000],
      [2, NOW + 2 * WALK_HALF_LIFE_MS],
      [1, NOW + 2 * WALK_HALF_LIFE_MS + 60_000],
    ],
  },
];

// One region's records after each case's sightings, as the web's history keeps them.
function historyCases(): unknown[] {
  return HISTORY_CASES.map(({ name, writes }) => {
    const items = new Map<string, string>();
    const history = new WalkHistory(() => ({
      getItem: (key) => items.get(key) ?? null,
      setItem: (key, value) => {
        items.set(key, value);
      },
      removeItem: (key) => {
        items.delete(key);
      },
    }));
    for (const [key, at] of writes) {
      history.record("nyc", key, at);
    }
    return {
      name,
      writes,
      records: [...history.records("nyc")]
        .sort(([left], [right]) => left - right)
        .map(([key, { weight, at }]) => [key, weight, at]),
    };
  });
}

// The walk graph with its bowed way walked once, six weeks ago, and its straight way often.
function walkedField(): {
  graph: RoutingGraph;
  records: Map<number, WalkRecord>;
  field: FamiliarField;
} {
  const graph = walkGraph();
  const records = new Map<number, WalkRecord>([
    ...BOWED.map((edge): [number, WalkRecord] => [
      edgeDurableKey(graph, edge),
      { weight: 1, at: NOW - 1.5 * WALK_HALF_LIFE_MS },
    ]),
    ...STRAIGHT.map((edge): [number, WalkRecord] => [
      edgeDurableKey(graph, edge),
      { weight: 5, at: NOW },
    ]),
  ]);
  const field = familiarField(graph, records, NOW);
  if (field === null) {
    throw new Error("the walked graph has no familiar edge");
  }
  return { graph, records, field };
}

// Each record as [durable key, weight, epoch ms], the field's bytes per edge, then the lines the
// glow is drawn from and the nonzero pixels of its tiles over the bowed way's midpoint.
function heatCase(): unknown {
  const { graph, records, field } = walkedField();
  const lines = heatLines(graph, field);
  return {
    graph: "walk",
    now: NOW,
    records: [...records].map(([key, { weight, at }]) => [key, weight, at]),
    bytes: Array.from(field.edges),
    lines: Array.from(lines),
    tiles: [11, 13, 16].map((z) => {
      const x = Math.floor(projectX(NODES[2].lng, z) / HEAT_TILE_SIZE);
      const y = Math.floor(projectY(NODES[2].lat, z) / HEAT_TILE_SIZE);
      const alpha = heatAlpha(lines, z, x, y);
      const pixels: [number, number][] = [];
      alpha.forEach((value, pixel) => {
        if (value !== 0) {
          pixels.push([pixel, value]);
        }
      });
      return { z, x, y, pixels };
    }),
  };
}

// What each walk over the corner graph is drawn at, per edge.
function joinCases(): unknown {
  return {
    graph: "corner",
    cases: JOIN_CASES.map(({ name, walked }) => {
      const strengths = new Uint8Array(cornerGraph().edgeCount);
      for (const [edge, strength] of walked) {
        strengths[edge] = strength;
      }
      return {
        name,
        walked: Array.from(strengths),
        drawn: Array.from(joinWalks(cornerGraph(), strengths)),
      };
    }),
  };
}

const FAMILIAR_WEIGHTS = [0, 0.05, 0.25, 0.5, 0.75, 1, 2, 5, 100];
const DECAY_DAYS = [0, 1, 15, 30, 60, 130, 300];

/** The matcher's constants, its graphs, its cases and the familiarity decay, as the web computes them. */
export function exportWalks(): unknown {
  return {
    constants: {
      tracker: {
        COVER_SHARE,
        MATCH_METERS,
        MAX_ACCURACY_METERS,
        MAX_WALK_METERS_PER_SECOND,
        MIN_COVER_METERS,
        PASS_MS,
      },
      gap: {
        FILL_AFTER_MS,
        MAX_GAP_MS,
        MIN_GAP_METERS_PER_SECOND,
        PLAUSIBLE_DETOUR,
      },
      familiar: {
        FAMILIAR_REACH,
        FORGOTTEN_WEIGHT,
        WALK_HALF_LIFE_MS,
      },
    },
    graphs: Object.fromEntries(
      Object.entries(GRAPHS).map(([name, build]) => [
        name,
        describeGraph(build()),
      ]),
    ),
    // Each fix in turn, as the page feeds it: the tracker's keys, the gap filler's, and which of the
    // gap's keys the tracker lets count (`fresh`). The page records `tracked` and `filled`.
    walks: walks().map(({ name, graph: graphName, fixes }) => {
      const graph = GRAPHS[graphName]();
      const index = buildSnapIndex(graph);
      const tracker = new WalkTracker();
      const gaps = new WalkGaps();
      return {
        name,
        graph: graphName,
        steps: fixes.map((step) => {
          const tracked = tracker.observe(step, graph, index);
          const gap = gaps.observe(step, graph, index);
          const filled = tracker.fresh(gap, step.at);
          return { fix: step, tracked, gap, filled };
        }),
      };
    }),
    // `crossed` between a fix halfway along `first` and one halfway along `last`, the keys sorted.
    gaps: GAPS.map((gap) => {
      const graph = GRAPHS[gap.graph]();
      const from = midway(graph, gap.first, 0);
      const to = midway(graph, gap.last, gap.meters / gap.metersPerSecond);
      return {
        ...gap,
        from,
        to,
        keys: crossed(graph, buildSnapIndex(graph), from, to).sort(
          (left, right) => left - right,
        ),
      };
    }),
    // One region's records after each case's sightings: [durable key, weight, epoch ms], by key.
    history: historyCases(),
    heat: heatCase(),
    joins: joinCases(),
    familiar: {
      // The familiarity byte (0..254) for a decayed walk count.
      bytes: FAMILIAR_WEIGHTS.map((weight) => ({
        weight,
        byte: familiarByte(weight),
      })),
      // One walk's weight after `days`.
      decay: DECAY_DAYS.map((days) => ({
        days,
        weight: decayedWeight({ weight: 1, at: 0 }, days * 24 * 60 * 60 * 1000),
      })),
    },
  };
}
