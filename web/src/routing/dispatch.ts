// Serial, since a search reads fields a rebuild replaces; superseded requests are answered `stale` unrun.

import { cityById } from "../cities";
import { setFeedMap } from "../data/feeds";
import {
  CoreCity,
  isTrap,
  type LocalClock,
  localClock,
  type ReadFile,
  type ReadTile,
  restartCore,
} from "./core";
import type { RouteWeights } from "./cost";
import type { FamiliarField } from "./familiar";
import type { RouterRequest, RouterResponse } from "./protocol";
import type { RouteClock } from "./route-time";

/** The worker's router: takes each request, and posts its answer when it has run. */
export interface Dispatch {
  /** Takes a request: new feeds at once, the rest in turn; the answer goes to `post`. */
  receive(request: RouterRequest): Promise<void>;
}

/** Where the worker's core reads its files, and how it starts. */
export interface CoreHost {
  /** Resolves once the WebAssembly module is instantiated. */
  started: Promise<unknown>;
  read: ReadFile;
  readTile: ReadTile;
}

function describe(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

type Coalesced = "route" | "plan" | "waypoints";
type Coalescing = Extract<
  RouterRequest,
  { type: "route" | "drag:move" | "plan" | "waypoints" }
>;

function coalesced(request: RouterRequest): Coalesced | null {
  if (request.type === "route" || request.type === "drag:move") {
    return "route";
  } else if (request.type === "plan") {
    return "plan";
  } else if (request.type === "waypoints") {
    return "waypoints";
  } else {
    return null;
  }
}

function coalescing(request: RouterRequest): request is Coalescing {
  return coalesced(request) !== null;
}

// A task, not a microtask: microtasks drain before any message event, so nothing would get in.
function breathe(): Promise<void> {
  return new Promise((resolve) => {
    setTimeout(resolve, 0);
  });
}

/** A router over `host`'s core, posting each answer, or `stale` for a superseded request, to `post`. */
export function createDispatch(
  host: CoreHost,
  post: (response: RouterResponse) => void,
): Dispatch {
  const queue: RouterRequest[] = [];
  let running = false;
  // One city at a time: WebAssembly memory never shrinks, so a second city's graph would stay.
  let active: CoreCity | null = null;
  // Kept for every city, so a city loaded again routes on the same walks.
  const familiar = new Map<string, FamiliarField | null>();
  let pollenOff: readonly string[] = [];

  // A moved endpoint makes the running plan pointless while the frame the reader is watching waits.
  function planOvertaken(): boolean {
    return queue.some((queued) => {
      const answer = coalesced(queued);
      return answer === "plan" || answer === "route";
    });
  }

  async function overtaken(): Promise<boolean> {
    await breathe();
    return planOvertaken();
  }

  // A trapped instance may have corrupt memory, so it goes whole, with the city built on it.
  function recover(error: unknown): void {
    if (isTrap(error)) {
      console.error("the routing core trapped; restarting it:", error);
      active = null;
      restartCore();
      post({ type: "lost" });
    }
  }

  function fail(id: number, error: unknown): void {
    recover(error);
    post({ type: "error", id, message: describe(error) });
  }

  // Requests without a reply have no one to tell, so a failure is logged.
  function quietly(apply: (city: CoreCity) => void): void {
    if (active === null) {
      return;
    }
    try {
      apply(active);
    } catch (error) {
      console.error("routing request failed:", error);
      recover(error);
    }
  }

  async function ready(
    cityId: string,
    clock: RouteClock,
    weights: RouteWeights,
  ): Promise<{ city: CoreCity; local: LocalClock }> {
    const city = active;
    if (city === null || city.city.id !== cityId) {
      throw new Error(`no routing graph loaded for ${cityId}`);
    }
    const local = localClock(clock.dateMs, city.city.timeZone);
    await city.ready(local, weights);
    return { city, local };
  }

  function load(request: Extract<RouterRequest, { type: "load" }>): void {
    if (active?.city.id === request.cityId) {
      return;
    }
    const city = cityById(request.cityId);
    if (city === null || city === undefined) {
      throw new Error(`no city ${request.cityId}`);
    }
    const previous = active;
    active = null;
    previous?.free();
    const loaded = new CoreCity(
      city,
      new Uint8Array(request.buffer),
      request.identity,
      host.read,
    );
    loaded.setPollenOff(pollenOff);
    loaded.setFamiliar(familiar.get(request.cityId) ?? null);
    active = loaded;
  }

  async function handle(request: RouterRequest): Promise<void> {
    switch (request.type) {
      case "load":
        // Otherwise an out-of-memory decode would leave the page thinking the city loaded.
        try {
          await host.started;
          load(request);
          post({ type: "loaded", id: request.id });
        } catch (error) {
          fail(request.id, error);
        }
        return;
      case "feeds":
        setFeedMap(request.feeds);
        return;
      case "reset":
        quietly((city) => city.resetCache());
        return;
      case "familiar":
        familiar.set(request.cityId, request.field);
        if (active?.city.id === request.cityId) {
          quietly((city) => city.setFamiliar(request.field));
        }
        return;
      case "pollen":
        pollenOff = request.off;
        quietly((city) => city.setPollenOff(pollenOff));
        return;
      case "drag:start":
        quietly((city) => city.dragStart(request.which));
        return;
      case "drag:end":
        quietly((city) => city.dragEnd());
        return;
      case "plan": {
        const { cityId, clock, start, dest, weights, wind } = request.request;
        try {
          const { city, local } = await ready(cityId, clock, weights);
          if (planOvertaken()) {
            post({ type: "stale", id: request.id });
            return;
          }
          let previewed = false;
          const plan = await city.plan(
            { start, dest, clock: local, weights, wind },
            host.readTile,
            (result) => {
              if (!previewed) {
                previewed = true;
                post({ type: "preview", id: request.id, result });
              }
            },
            overtaken,
          );
          if (plan === null) {
            post({ type: "stale", id: request.id });
          } else {
            post({ type: "done", id: request.id, plan });
          }
        } catch (error) {
          fail(request.id, error);
        }
        return;
      }
      case "waypoints": {
        const { cityId, clock, weights, steps } = request;
        try {
          const { city, local } = await ready(cityId, clock, weights);
          if (queue.some((queued) => coalesced(queued) === "waypoints")) {
            post({ type: "stale", id: request.id });
            return;
          }
          post({
            type: "waypoints",
            id: request.id,
            plan: city.waypoints(local, weights, steps),
          });
        } catch (error) {
          fail(request.id, error);
        }
        return;
      }
      default: {
        try {
          const { city, local } = await ready(
            request.cityId,
            request.clock,
            request.weights,
          );
          if (queue.some((queued) => coalesced(queued) === "route")) {
            post({ type: "stale", id: request.id });
            return;
          }
          const reply =
            request.type === "route"
              ? city.route(request.start, request.dest, local, request.weights)
              : city.dragMove(
                  request.anchor,
                  request.moving,
                  local,
                  request.weights,
                  request.anchorSeconds,
                );
          post({
            type: "result",
            id: request.id,
            result: reply.result,
            changed: reply.changed,
            shadeRebuilt: reply.shadeRebuilt,
            shadeLost: reply.shadeLost,
          });
        } catch (error) {
          fail(request.id, error);
        }
        return;
      }
    }
  }

  // Pins go last: their DP can outlast the search and draws nothing the reader is waiting for.
  function takeNext(): RouterRequest | undefined {
    const drawn = queue.findIndex((queued) => queued.type !== "waypoints");
    return queue.splice(drawn === -1 ? 0 : drawn, 1)[0];
  }

  async function pump(): Promise<void> {
    if (running) {
      return; // the running pump drains everything queued behind it, including this
    }
    running = true;
    try {
      while (queue.length > 0) {
        const request = takeNext();
        if (!request) {
          break;
        }
        if (
          coalescing(request) &&
          queue.some((queued) => coalesced(queued) === coalesced(request))
        ) {
          post({ type: "stale", id: request.id });
        } else {
          try {
            await handle(request);
          } catch (error) {
            // Every case answers its own failures; this keeps the queue moving if one slips by.
            if ("id" in request) {
              fail(request.id, error);
            } else {
              console.error("routing request failed:", error);
              recover(error);
            }
          }
        }
      }
    } finally {
      running = false;
    }
  }

  return {
    receive(request: RouterRequest): Promise<void> {
      // Out of turn: a queued plan may be waiting on these very feeds.
      if (request.type === "feeds") {
        return handle(request);
      } else {
        queue.push(request);
        return pump();
      }
    },
  };
}
