// The worker's queue over the real core: what is answered, what is coalesced, what goes stale.

import { expect, test } from "bun:test";
import { CoreCity, localClock } from "./core";
import {
  CITY,
  CLOCK,
  dest,
  graphBytes,
  NYC,
  PLAN_WEIGHTS,
  snapAtNode,
  start,
  weights,
} from "./core.fixture";
import { type CoreHost, createDispatch } from "./dispatch";
import type { RouteRequest, RouterRequest, RouterResponse } from "./protocol";
import type { RouteResult } from "./search";

if (NYC === null || NYC === undefined) {
  throw new Error("no nyc in cities.json");
}
const NYC_CITY = NYC;

const NO_FILES: CoreHost = {
  started: Promise.resolve(),
  read: async () => null,
  readTile: async () => null,
};

function idOf(response: RouterResponse): number | null {
  return "id" in response ? response.id : null;
}

function signature(result: RouteResult | null): string {
  return result
    ? result.steps
        .map((step) => `${step.edge}${step.forward ? "f" : "b"}`)
        .join(";")
    : "∅";
}

function loadMessage(id = 0): Extract<RouterRequest, { type: "load" }> {
  return {
    type: "load",
    id,
    cityId: CITY,
    buffer: graphBytes(),
    identity: { hash: "", keyHash: "" },
  };
}

async function fakeWorker(host: CoreHost = NO_FILES): Promise<{
  receive: (request: RouterRequest) => Promise<void>;
  sent: RouterResponse[];
}> {
  const sent: RouterResponse[] = [];
  const dispatch = createDispatch(host, (response) => sent.push(response));
  await dispatch.receive(loadMessage());
  sent.length = 0;
  return { receive: (request) => dispatch.receive(request), sent };
}

function routeMessage(
  id: number,
  routeWeights = weights(0.8, 0, false),
): { type: "route"; id: number } & RouteRequest {
  return {
    type: "route",
    id,
    cityId: CITY,
    clock: CLOCK,
    weights: routeWeights,
    start,
    dest,
  };
}

function dragMessage(id: number, node: number, edge: number): RouterRequest {
  return {
    type: "drag:move",
    id,
    cityId: CITY,
    clock: CLOCK,
    weights: weights(0.8, 0, false),
    anchor: start,
    moving: snapAtNode(node, edge),
    anchorSeconds: 0,
  };
}

function planMessage(id: number): RouterRequest {
  return {
    type: "plan",
    id,
    request: { cityId: CITY, clock: CLOCK, start, dest, weights: PLAN_WEIGHTS },
  };
}

test("a route request answers with the route: the leafy way once trees count", async () => {
  const worker = await fakeWorker();
  await worker.receive(routeMessage(7, weights(0, 0, false)));
  await worker.receive(routeMessage(8));
  const [bare, leafy] = worker.sent;
  expect(bare).toMatchObject({ type: "result", id: 7, changed: true });
  expect(leafy).toMatchObject({ type: "result", id: 8, changed: true });
  if (bare.type === "result" && leafy.type === "result") {
    expect(signature(bare.result)).toBe("0f;1f");
    expect(signature(leafy.result)).toContain("2f;3f");
    expect(leafy.result?.path.lats).toBeInstanceOf(Float64Array);
  }
});

test("only the newest of several queued route requests is searched", async () => {
  const worker = await fakeWorker();
  await Promise.all([
    worker.receive(routeMessage(1)),
    worker.receive(routeMessage(2)),
    worker.receive(routeMessage(3)),
  ]);
  expect(
    worker.sent.map((response) => [response.type, idOf(response)]),
  ).toEqual([
    ["stale", 1],
    ["stale", 2],
    ["result", 3],
  ]);
});

test("a drag coalesces to the frame the cursor is on", async () => {
  const worker = await fakeWorker();
  await Promise.all([
    worker.receive({ type: "drag:start", which: "dest" }),
    worker.receive(dragMessage(1, 1, 0)),
    worker.receive(dragMessage(2, 2, 2)),
    worker.receive(dragMessage(3, 3, 1)),
  ]);
  expect(
    worker.sent.map((response) => [response.type, idOf(response)]),
  ).toEqual([
    ["stale", 1],
    ["stale", 2],
    ["result", 3],
  ]);
  const [, , solved] = worker.sent;
  expect(solved.type === "result" && solved.result?.dest.edge).toBe(1);
});

test("a plan previews its max-scenic route and closes with the planned set", async () => {
  const worker = await fakeWorker();
  await worker.receive(routeMessage(3, PLAN_WEIGHTS));
  await worker.receive(planMessage(4));
  const [routed, preview, done] = worker.sent;
  expect(worker.sent.slice(1).map((response) => response.type)).toEqual([
    "preview",
    "done",
  ]);
  if (
    routed.type === "result" &&
    preview.type === "preview" &&
    done.type === "done"
  ) {
    expect(signature(preview.result)).toBe(signature(routed.result));
    expect(done.plan.superseded).toBe(false);
    const cards = done.plan.routes.map((route) => signature(route.result));
    expect(cards).toHaveLength(2);
    expect(cards[0]).toContain("2f;3f");
    expect(cards[1]).toBe("0f;1f");
  }
});

test("only the newest of several queued plans is planned", async () => {
  const worker = await fakeWorker();
  await Promise.all([
    worker.receive(planMessage(1)),
    worker.receive(planMessage(2)),
  ]);
  expect(worker.sent[0]).toEqual({ type: "stale", id: 1 });
  expect(worker.sent.slice(1).every((response) => idOf(response) === 2)).toBe(
    true,
  );
  expect(worker.sent.at(-1)?.type).toBe("done");
});

test("a plan a drag frame overtakes while its files load is never run", async () => {
  let release = (): void => {};
  const loading = new Promise<void>((resolve) => {
    release = resolve;
  });
  const worker = await fakeWorker({
    ...NO_FILES,
    read: async () => {
      await loading;
      return null;
    },
  });
  // Sun pricing reads the shade bake, so the plan waits on the file while the frame arrives.
  const sunny: RouterRequest = {
    type: "plan",
    id: 1,
    request: {
      cityId: CITY,
      clock: CLOCK,
      start,
      dest,
      weights: { ...PLAN_WEIGHTS, shade: 1 },
    },
  };
  const planning = worker.receive(sunny);
  const dragging = worker.receive(dragMessage(2, 3, 1));
  release();
  await Promise.all([planning, dragging]);
  expect(
    worker.sent.map((response) => [response.type, idOf(response)]),
  ).toEqual([
    ["stale", 1],
    ["result", 2],
  ]);
});

test("only the newest of several queued waypoint requests is planned", async () => {
  const worker = await fakeWorker();
  await worker.receive(routeMessage(1));
  const [routed] = worker.sent;
  const steps = routed.type === "result" ? (routed.result?.steps ?? []) : [];
  worker.sent.length = 0;
  const pins = (id: number): RouterRequest => ({
    type: "waypoints",
    id,
    cityId: CITY,
    clock: CLOCK,
    weights: weights(0.8, 0, false),
    steps,
  });
  await Promise.all([worker.receive(pins(2)), worker.receive(pins(3))]);
  expect(
    worker.sent.map((response) => [response.type, idOf(response)]),
  ).toEqual([
    ["stale", 2],
    ["waypoints", 3],
  ]);
  const [, planned] = worker.sent;
  expect(planned.type === "waypoints" && planned.plan.rides).toBe(false);
});

test("a route queued behind a set of pins is searched first", async () => {
  const worker = await fakeWorker();
  await Promise.all([
    // Holds the queue while the pins and the route line up behind it.
    worker.receive(planMessage(3)),
    worker.receive({
      type: "waypoints",
      id: 1,
      cityId: CITY,
      clock: CLOCK,
      weights: weights(0.8, 0, false),
      steps: [],
    }),
    worker.receive(routeMessage(2)),
  ]);
  expect(
    worker.sent.map((response) => [response.type, idOf(response)]),
  ).toEqual([
    ["stale", 3],
    ["result", 2],
    ["waypoints", 1],
  ]);
});

test("a request for a city with no graph is an error, not a crash", async () => {
  const worker = await fakeWorker();
  await worker.receive({ ...routeMessage(9), cityId: "sf" });
  expect(worker.sent.map((response) => response.type)).toEqual(["error"]);
});

test("a graph the worker cannot decode is reported, and so is what queued behind it", async () => {
  const sent: RouterResponse[] = [];
  const dispatch = createDispatch(NO_FILES, (response) => sent.push(response));
  await Promise.all([
    dispatch.receive({ ...loadMessage(1), buffer: new ArrayBuffer(16) }),
    dispatch.receive(routeMessage(2)),
  ]);
  expect(sent.map((response) => [response.type, idOf(response)])).toEqual([
    ["error", 1],
    ["error", 2],
  ]);
});

test("a core that traps is restarted, and the city routes again once loaded again", async () => {
  const worker = await fakeWorker();
  const nowhere = { ...start, edge: 1e9 };
  await worker.receive({ ...routeMessage(1), start: nowhere });
  expect(worker.sent.map((response) => response.type)).toEqual([
    "lost",
    "error",
  ]);
  await worker.receive({ type: "reset" });
  await worker.receive(routeMessage(2));
  await worker.receive(loadMessage(3));
  await worker.receive(routeMessage(4));
  expect(
    worker.sent.slice(2).map((response) => [response.type, idOf(response)]),
  ).toEqual([
    ["error", 2],
    ["loaded", 3],
    ["result", 4],
  ]);
});

test("loading another city drops the first, which loads again when asked", async () => {
  const worker = await fakeWorker();
  await worker.receive({ ...loadMessage(1), cityId: "sf" });
  await worker.receive(routeMessage(2));
  await worker.receive(loadMessage(3));
  await worker.receive(routeMessage(4));
  expect(
    worker.sent.map((response) => [response.type, idOf(response)]),
  ).toEqual([
    ["loaded", 1],
    ["error", 2],
    ["loaded", 3],
    ["result", 4],
  ]);
});

test("a plan overtaken between its searches is dropped, and the city still routes", async () => {
  const city = new CoreCity(
    NYC_CITY,
    new Uint8Array(graphBytes()),
    { hash: "", keyHash: "" },
    async () => null,
  );
  const clock = localClock(CLOCK.dateMs, NYC_CITY.timeZone);
  city.prepare(clock, PLAN_WEIGHTS);
  let asked = 0;
  const plan = await city.plan(
    { start, dest, clock, weights: PLAN_WEIGHTS },
    async () => null,
    () => {},
    async () => {
      asked += 1;
      return true;
    },
    0,
  );
  expect(plan).toBeNull();
  expect(asked).toBe(1);
  expect(
    signature(city.route(start, dest, clock, PLAN_WEIGHTS).result),
  ).toContain("2f;3f");
});
