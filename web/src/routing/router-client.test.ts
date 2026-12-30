// A fake port wired straight to the dispatcher: the app's code minus the Worker.

import { expect, test } from "bun:test";
import {
  CITY,
  CLOCK,
  dest,
  graph,
  graphBytes,
  PLAN_WEIGHTS,
  start,
} from "./core.fixture";
import { createDispatch } from "./dispatch";
import type { RouteRequest, RouterRequest, RouterResponse } from "./protocol";
import { RouterClient, type RouterPort } from "./router-client";
import type { RouteResult } from "./search";

const routeRequest: RouteRequest = {
  cityId: CITY,
  clock: CLOCK,
  weights: PLAN_WEIGHTS,
  start,
  dest,
};

const request: RouteRequest = routeRequest;

function client(): RouterClient {
  const port: RouterPort = {
    onmessage: null,
    onerror: null,
    onmessageerror: null,
    postMessage: (message) => {
      void dispatch.receive(message);
    },
  };
  const dispatch = createDispatch(
    {
      started: Promise.resolve(),
      read: async () => null,
      readTile: async () => null,
    },
    (response: RouterResponse) => {
      port.onmessage?.({ data: response } as MessageEvent<RouterResponse>);
    },
  );
  void dispatch.receive({
    type: "load",
    id: -1,
    cityId: CITY,
    buffer: graphBytes(),
    identity: { hash: "", keyHash: "" },
  });
  return new RouterClient(port);
}

test("a plan resolves with the planned set, having previewed its first route", async () => {
  const router = client();
  const routed = await router.route(routeRequest);
  const previewed: RouteResult[] = [];
  const plan = await router.plan(request, (result) => previewed.push(result));
  expect(plan?.routes).toHaveLength(2);
  expect(plan?.superseded).toBe(false);
  expect(previewed).toHaveLength(1);
  expect(previewed[0].steps).toEqual(routed?.result?.steps ?? []);
  expect(plan?.routes[0].result.steps).toEqual(previewed[0].steps);
});

test("a plan a newer one overtakes resolves null", async () => {
  const router = client();
  const overtaken = router.plan(request, () => {});
  const newest = router.plan(request, () => {});
  expect(await overtaken).toBeNull();
  expect(await newest).not.toBeNull();
});

test("a route request posts the protocol's fields and nothing a caller hung on it", () => {
  const posted: RouterRequest[] = [];
  const port: RouterPort = {
    onmessage: null,
    onerror: null,
    onmessageerror: null,
    postMessage: (message) => {
      posted.push(message);
    },
  };
  // A deck's own solver takes the graph; the whole decoded thing would be cloned across the thread.
  void new RouterClient(port).route({ ...routeRequest, graph } as RouteRequest);
  expect(posted).toHaveLength(1);
  expect(Object.keys(posted[0]).sort()).toEqual([
    "cityId",
    "clock",
    "dest",
    "id",
    "start",
    "type",
    "weights",
  ]);
});

// A worker whose chunk 404s only ever fires `onerror`.
test("a failed worker rejects what is waiting and what is asked afterwards", async () => {
  const port: RouterPort = {
    onmessage: null,
    onerror: null,
    onmessageerror: null,
    postMessage: () => {},
  };
  const router = new RouterClient(port);
  const routing = router.route(routeRequest);
  const planning = router.plan(request, () => {});
  port.onerror?.(new Error("chunk load failed"));

  await expect(routing).rejects.toThrow(/routing worker/);
  await expect(planning).rejects.toThrow(/routing worker/);
  await expect(router.route(routeRequest)).rejects.toThrow(/routing worker/);
  await expect(router.plan(request, () => {})).rejects.toThrow(
    /routing worker/,
  );
  const otherPort: RouterPort = {
    onmessage: null,
    onerror: null,
    onmessageerror: null,
    postMessage: () => {},
  };
  const asked = new RouterClient(otherPort).dragMove({
    cityId: CITY,
    clock: CLOCK,
    weights: PLAN_WEIGHTS,
    anchor: start,
    moving: dest,
    anchorSeconds: 0,
  });
  otherPort.onmessageerror?.(new Error("uncloneable"));
  await expect(asked).rejects.toThrow(/routing worker/);
});
