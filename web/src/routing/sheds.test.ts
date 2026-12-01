import { expect, test } from "bun:test";
import { graphHashOf } from "../../scripts/graph-hash";
import { NO_GEOMETRY, NO_SOURCE_ID, type RoutingGraph } from "./graph";
import { parseShedFile, serializeShedFile } from "./shed-file";
import {
  decodeSheds,
  MERGE_TOLERANCE_DAYS,
  SHED_EPOCH_DAY,
  type Shed,
  type ShedHistory,
  shedDay,
  shedsOn,
} from "./sheds";
import {
  FIXTURE_EDGES,
  type FixtureShed,
  fixtureDepth,
  fixtureDurable,
  fixtureJob,
  GRAPH_KEY_HASH,
  LAST_DAY,
  SHEDS,
  SHEDS_TSV,
} from "./sheds.fixture";

// Expected records come from the prototype's CSV, not a writer; the text is only a regression pin.

const history = decodeSheds(SHEDS_TSV);

const DEGREES = Math.PI / 180;
const MIDTOWN = { lat: 40.75, lng: -73.98 };
const QUANTUM = 1e-6;
const SIDE_SHIFT = 3; // the graph's kind-and-side byte, bits 3-5

// Geometry-less straight edges named with the fixture's key space, or nothing would resolve onto it.
function straightGraph(edgeCount: number, ...bearings: number[]): RoutingGraph {
  const nodeQx = new Int32Array(edgeCount + 1);
  const nodeQy = new Int32Array(edgeCount + 1);
  const edgeNodeA = new Uint32Array(edgeCount);
  const edgeNodeB = new Uint32Array(edgeCount);
  const span = 0.001; // degrees of latitude
  for (let edge = 0; edge < edgeCount; edge++) {
    const bearing = bearings[edge % bearings.length] * DEGREES;
    nodeQx[edge + 1] = Math.round(
      (span * Math.sin(bearing)) / Math.cos(MIDTOWN.lat * DEGREES) / QUANTUM,
    );
    nodeQy[edge + 1] = Math.round((span * Math.cos(bearing)) / QUANTUM);
    edgeNodeA[edge] = 0;
    edgeNodeB[edge] = edge + 1;
  }
  return {
    keyHash: GRAPH_KEY_HASH,
    edgeCount,
    nodeCount: edgeCount + 1,
    originLat: MIDTOWN.lat,
    originLng: MIDTOWN.lng,
    scale: QUANTUM,
    nodeQx,
    nodeQy,
    edgeNodeA,
    edgeNodeB,
    edgeGeomOffset: new Uint32Array(edgeCount).fill(NO_GEOMETRY),
    edgeGeomCount: new Uint16Array(edgeCount),
  } as unknown as RoutingGraph;
}

// A key placed outside the graph exercises a span with no edge.
function movedGraph(
  edgeCount: number,
  place: (edge: number) => number,
): RoutingGraph {
  const graph = straightGraph(edgeCount, 0);
  graph.edgeSourceId = new Uint32Array(edgeCount).fill(NO_SOURCE_ID);
  graph.edgeOrdinal = new Uint8Array(edgeCount);
  graph.edgeKindSide = new Uint8Array(edgeCount);
  for (const edge of FIXTURE_EDGES) {
    const at = place(edge);
    if (at >= 0 && at < edgeCount) {
      const { sourceId, side, ordinal } = fixtureDurable(edge);
      graph.edgeSourceId[at] = sourceId;
      graph.edgeOrdinal[at] = ordinal;
      graph.edgeKindSide[at] = side << SIDE_SHIFT;
    }
  }
  return graph;
}

function namedGraph(edgeCount: number): RoutingGraph {
  return movedGraph(edgeCount, (edge) => edge);
}

const EDGE_COUNT = Math.max(...FIXTURE_EDGES) + 1;
const graph = namedGraph(EDGE_COUNT);

// The oracle the run merge is checked against.
function standingOn(day: number): FixtureShed[] {
  return SHEDS.filter(
    (shed) => shed.first <= day && (shed.close === null || shed.close >= day),
  );
}

// Spans sorted by edge on both sides; the stored durable-key order isn't asserted.
function normalize(sheds: readonly Shed[]): string {
  return JSON.stringify(
    sheds
      .map((shed) => ({
        ...shed,
        spans: [...shed.spans].sort((left, right) => left.edge - right.edge),
      }))
      .sort((left, right) =>
        JSON.stringify(left).localeCompare(JSON.stringify(right)),
      ),
  );
}

function fromFixture(sheds: FixtureShed[]): string {
  return normalize(
    sheds.map((shed) => ({
      first: shed.first,
      close: shed.close,
      confidence: shed.confidence / 255,
      spans: shed.spans.map(({ edge, t0, t1 }) => ({
        edge,
        t0: t0 / 255,
        t1: t1 / 255,
        depth: fixtureDepth(edge) / 10,
      })),
    })),
  );
}

function fromReader(sheds: Shed[]): string {
  return normalize(sheds);
}

function probeDays(): Set<number> {
  const days = new Set<number>([LAST_DAY + 1, LAST_DAY + 400]);
  for (const shed of SHEDS) {
    for (const day of [shed.first - 1, shed.first, shed.first + 1]) {
      days.add(day);
    }
    if (shed.close !== null) {
      for (const day of [shed.close - 1, shed.close, shed.close + 1]) {
        days.add(day);
      }
    }
  }
  return days;
}

test("the file round-trips to the bytes checked in", () => {
  expect(serializeShedFile(parseShedFile(SHEDS_TSV))).toBe(SHEDS_TSV);
});

test("the file holds one job per fixture record, in job order", () => {
  const file = parseShedFile(SHEDS_TSV);
  expect(history.graphKeyHash).toBe(GRAPH_KEY_HASH);
  expect(file.records.map((record) => record.job)).toEqual(
    SHEDS.map((_, order) => fixtureJob(order)).sort(),
  );
  for (const [order, shed] of SHEDS.entries()) {
    const record = file.records.find((held) => held.job === fixtureJob(order));
    expect(record?.confidence).toBe(shed.confidence);
    expect(record?.spans).toEqual(
      expect.arrayContaining(
        shed.spans.map((span) => ({
          ...fixtureDurable(span.edge),
          t0: span.t0,
          t1: span.t1,
          depth: fixtureDepth(span.edge),
        })),
      ),
    );
  }
});

test("columns are found by name, not position", () => {
  const lines = SHEDS_TSV.split("\n");
  const header = lines.findIndex((line) => line.startsWith("job\t"));
  const swap = (line: string): string => {
    const fields = line.split("\t");
    return [fields[11], ...fields.slice(1, 11), fields[0]].join("\t");
  };
  const reordered = [
    ...lines.slice(0, header),
    ...lines.slice(header).map((line) => (line === "" ? line : swap(line))),
  ].join("\n");
  expect(parseShedFile(reordered)).toEqual(parseShedFile(SHEDS_TSV));
});

test("the writer refuses a field that would break a line", () => {
  const file = parseShedFile(SHEDS_TSV);
  for (const bad of ["WEST\t20 STREET", "WEST\n20 STREET"]) {
    file.records[0].street = bad;
    expect(() => serializeShedFile(file)).toThrow("break");
  }
});

test("a shed decodes on the first and last day it stood, and not around them", () => {
  for (const shed of SHEDS) {
    for (const day of [shed.first, shed.close ?? shed.first + 1]) {
      expect(fromReader(shedsOn(graph, history, day))).toBe(
        fromFixture(standingOn(day)),
      );
    }
    expect(
      shedsOn(graph, history, shed.first - 1).map((decoded) => decoded.first),
    ).not.toContain(shed.first);
  }
});

test("every probed day decodes the records the file was built from", () => {
  for (const day of probeDays()) {
    expect(fromReader(shedsOn(graph, history, day))).toBe(
      fromFixture(standingOn(day)),
    );
  }
});

// Day numbers from SHED_EPOCH_DAY; `seen` is day 100.
function oneJob(runs: string): ShedHistory {
  const iso = (day: number): string =>
    new Date(Date.UTC(2026, 2, 2 + day)).toISOString().slice(0, 10);
  const text = [
    "version\t1",
    "city\tnyc",
    `keySpace\t${GRAPH_KEY_HASH}`,
    `through\t${iso(100)}`,
    `seen\t${iso(100)}`,
    "counts\t",
    "job\tbin\thouse\tstreet\tfirst_permit\tbbl\tlat\tlng\tfeet\truns\tconfidence\tspans",
    `104416464\t1\t1\tA STREET\t\t\t\t\t\t${runs.replace(/\d+/g, (day) => iso(Number(day)))}\t200\t${fixtureDurable(FIXTURE_EDGES[0]).sourceId}:${fixtureDurable(FIXTURE_EDGES[0]).side}:${fixtureDurable(FIXTURE_EDGES[0]).ordinal}:0:255:30`,
    "",
  ].join("\n");
  return decodeSheds(text);
}

function standingDays(job: ShedHistory, days: readonly number[]): Shed[][] {
  return days.map((day) => shedsOn(graph, job, day));
}

test("a renewal gap of up to a fortnight is one shed, a longer one is two", () => {
  const short = oneJob(`10..20,${20 + MERGE_TOLERANCE_DAYS}..40`);
  const long = oneJob(`10..20,${21 + MERGE_TOLERANCE_DAYS}..40`);
  const [during] = standingDays(short, [25]);
  expect(during).toHaveLength(1);
  expect(during[0]).toMatchObject({ first: 10, close: 40 });
  expect(standingDays(long, [25])[0]).toEqual([]);
  expect(standingDays(long, [20, 35]).map((day) => day[0]?.first)).toEqual([
    10,
    21 + MERGE_TOLERANCE_DAYS,
  ]);
});

test("a shed seen within a fortnight of `seen` stands on every later day", () => {
  const open = oneJob("10..");
  const lapsing = oneJob(`10..${101 - MERGE_TOLERANCE_DAYS}`);
  const closed = oneJob(`10..${100 - MERGE_TOLERANCE_DAYS}`);
  for (const day of [100, 101, 1000]) {
    expect(standingDays(open, [day])[0][0]).toMatchObject({ close: null });
    expect(standingDays(lapsing, [day])[0][0]).toMatchObject({ close: null });
    expect(standingDays(closed, [day])[0]).toEqual([]);
  }
  expect(
    standingDays(closed, [100 - MERGE_TOLERANCE_DAYS])[0][0],
  ).toMatchObject({ first: 10, close: 100 - MERGE_TOLERANCE_DAYS });
  expect(standingDays(open, [9])[0]).toEqual([]);
});

test("a query resolves its own copy of the spans", () => {
  const rebuilt = movedGraph(EDGE_COUNT, (edge) => EDGE_COUNT - 1 - edge);
  const day = SHEDS[0].first;
  const first = shedsOn(graph, history, day);
  const second = shedsOn(rebuilt, history, day);
  const third = shedsOn(graph, history, day);
  expect(fromReader(third)).toBe(fromReader(first));
  expect(second[0].spans[0].edge).toBe(EDGE_COUNT - 1 - first[0].spans[0].edge);
});

// Reversing the edge order is as thorough a renumbering as there is.
test("a shed lands on the same street after a rebuild renumbers every edge", () => {
  const rebuilt = movedGraph(EDGE_COUNT, (edge) => EDGE_COUNT - 1 - edge);
  let moved = 0;
  for (const day of probeDays()) {
    const before = shedsOn(graph, history, day);
    const after = shedsOn(rebuilt, history, day);
    expect(after.length).toBe(before.length);
    for (let record = 0; record < before.length; record++) {
      const positions = after[record].spans.map((span) => span.edge);
      expect(positions).toEqual(
        before[record].spans.map((span) => {
          moved += 1;
          return EDGE_COUNT - 1 - span.edge;
        }),
      );
      expect(positions).not.toContain(-1);
    }
  }
  expect(moved).toBeGreaterThan(0); // or the renumbering was never exercised
});

test("a file placed against another key space resolves no span at all", () => {
  const stale: ShedHistory = { ...history, graphKeyHash: "0000000000000000" };
  let resolved = 0;
  for (const day of probeDays()) {
    expect(shedsOn(graph, stale, day)).toEqual([]);
    for (const shed of shedsOn(graph, history, day)) {
      resolved += shed.spans.length;
    }
  }
  expect(resolved).toBeGreaterThan(0); // or the matching graph resolves nothing either
});

test("a Date maps to its own local calendar day", () => {
  expect(shedDay(new Date(2026, 2, 2, 23, 59))).toBe(0);
  expect(shedDay(new Date(2026, 2, 6, 0, 0))).toBe(4);
  expect(shedDay(new Date(2026, 9, 24, 12, 0))).toBe(236);
  expect(SHED_EPOCH_DAY).toBe("2026-03-02");
});

// Pinned to the FNV-1a 64 reference vectors, not the graph pass's output, to keep them independent.
test("the graph hash is FNV-1a 64", () => {
  const of = (text: string): string =>
    graphHashOf(new TextEncoder().encode(text));
  expect(of("")).toBe("cbf29ce484222325");
  expect(of("a")).toBe("af63dc4c8601ec8c");
  expect(of("foobar")).toBe("85944171f73967e8");
});
