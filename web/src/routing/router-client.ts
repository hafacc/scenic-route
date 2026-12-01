// An overtaken request is answered `stale`, which resolves to null.

import { feedMap } from "../data/feeds";
import { hasUnitMap } from "../data/url";
import type { FamiliarField } from "./familiar";
import { type GraphIdentity, graphBuffer } from "./graph";
import type {
  DragRequest,
  PlanReply,
  RouteRequest,
  RouterRequest,
  RouterResponse,
  WaypointRequest,
} from "./protocol";
import type { RouteResult } from "./search";
import type { WaypointPlan } from "./waypoints";

export interface RouteReply {
  result: RouteResult | null;
  changed: boolean;
  shadeRebuilt: boolean;
  shadeLost: boolean;
}

interface RouteSettle {
  kind: "route";
  resolve: (reply: RouteReply | null) => void;
  reject: (error: Error) => void;
}

interface LoadSettle {
  kind: "load";
  resolve: () => void;
  reject: (error: Error) => void;
}

interface PlanSettle {
  kind: "plan";
  resolve: (plan: PlanReply | null) => void;
  reject: (error: Error) => void;
  onPreview: (result: RouteResult) => void;
}

interface WaypointsSettle {
  kind: "waypoints";
  resolve: (plan: WaypointPlan | null) => void;
  reject: (error: Error) => void;
}

type Settle = RouteSettle | LoadSettle | PlanSettle | WaypointsSettle;

// So a test can drive the same code over a fake worker.
export interface RouterPort {
  postMessage(request: RouterRequest): void;
  onmessage: ((event: MessageEvent<RouterResponse>) => void) | null;
  // A worker whose chunk 404s, or an uncloneable reply, lands only here; otherwise requests hang forever.
  onerror: ((event: unknown) => void) | null;
  onmessageerror: ((event: unknown) => void) | null;
}

export class RouterClient {
  private readonly port: RouterPort;
  private readonly pending = new Map<number, Settle>();
  // Dropped when a load fails, so an out-of-memory decode is retried rather than remembered, and
  // when the worker drops the city: it holds one at a time, and none after its core traps.
  private readonly loads = new Map<string, Promise<void>>();
  private readonly identities = new Map<string, GraphIdentity>();
  private nextId = 1;
  // Once set, every later request is refused with the same error rather than left hanging.
  private dead: Error | null = null;

  constructor(port?: RouterPort) {
    this.port =
      port ??
      (new Worker(new URL("./worker.ts", import.meta.url), {
        type: "module",
      }) as RouterPort);
    // The worker waits for this before its first feed read, so it never reads the pointer twice.
    if (hasUnitMap()) {
      void feedMap()
        .catch(() => null)
        .then((feeds) => this.post({ type: "feeds", feeds }));
    }
    this.port.onerror = (): void => {
      this.die(new Error("the routing worker failed"));
    };
    this.port.onmessageerror = (): void => {
      this.die(
        new Error("the routing worker sent a reply that could not be read"),
      );
    };
    this.port.onmessage = (event: MessageEvent<RouterResponse>): void => {
      const response = event.data;
      if (response.type === "lost") {
        this.loads.clear();
        return;
      }
      const settle = this.pending.get(response.id);
      if (!settle) {
        return;
      }
      // The preview is the first of several answers, so the plan stays pending until `done`.
      if (response.type === "preview") {
        if (settle.kind === "plan") {
          settle.onPreview(response.result);
        }
        return;
      }
      this.pending.delete(response.id);
      if (response.type === "error") {
        settle.reject(new Error(response.message));
      } else if (response.type === "stale") {
        settle.resolve(null);
      } else if (response.type === "done") {
        if (settle.kind === "plan") {
          settle.resolve(response.plan);
        }
      } else if (response.type === "waypoints") {
        if (settle.kind === "waypoints") {
          settle.resolve(response.plan);
        }
      } else if (response.type === "loaded") {
        if (settle.kind === "load") {
          settle.resolve();
        }
      } else if (settle.kind === "route") {
        settle.resolve({
          result: response.result,
          changed: response.changed,
          shadeRebuilt: response.shadeRebuilt,
          shadeLost: response.shadeLost,
        });
      }
    };
  }

  // Resolves once decoded, so a caller can wait rather than search a city that never loaded.
  load(cityId: string, identity: GraphIdentity): Promise<void> {
    const loading = this.loads.get(cityId);
    if (loading) {
      return loading;
    }
    if (this.dead) {
      return Promise.reject(this.dead);
    }
    // The worker frees the city it held, so coming back must send this one again.
    this.loads.clear();
    this.identities.set(cityId, identity);
    const buffer = graphBuffer(cityId);
    if (!buffer) {
      return Promise.reject(
        new Error(`no downloaded graph bytes for ${cityId}`),
      );
    }
    const id = this.nextId++;
    const loaded = new Promise<void>((resolve, reject) => {
      this.pending.set(id, { kind: "load", resolve, reject });
      this.post({
        type: "load",
        id,
        cityId,
        buffer,
        identity: { hash: identity.hash, keyHash: identity.keyHash },
      });
    }).catch((error: unknown) => {
      if (this.loads.get(cityId) === loaded) {
        this.loads.delete(cityId);
      }
      throw error;
    });
    this.loads.set(cityId, loaded);
    return loaded;
  }

  // Sent ahead of a request for a city the worker no longer holds; its failure fails the request.
  private reload(cityId: string): void {
    const identity = this.identities.get(cityId);
    if (!this.loads.has(cityId) && identity !== undefined) {
      this.load(cityId, identity).catch(() => {});
    }
  }

  // Field by field, since a caller's request may hang the whole decoded graph off itself.
  route(request: RouteRequest): Promise<RouteReply | null> {
    const { cityId, clock, weights, start, dest } = request;
    return this.ask(cityId, (id) => ({
      type: "route",
      id,
      cityId,
      clock,
      weights,
      start,
      dest,
    }));
  }

  // `onPreview` gets the max-scenic route as soon as it's found, for the map to draw early.
  plan(
    request: RouteRequest,
    onPreview: (result: RouteResult) => void,
  ): Promise<PlanReply | null> {
    if (this.dead) {
      return Promise.reject(this.dead);
    }
    this.reload(request.cityId);
    const id = this.nextId++;
    return new Promise<PlanReply | null>((resolve, reject) => {
      this.pending.set(id, { kind: "plan", resolve, reject, onPreview });
      this.post({ type: "plan", id, request });
    });
  }

  // Resolves null where a newer route's pins overtook these, as `route` does.
  waypoints(request: WaypointRequest): Promise<WaypointPlan | null> {
    const { cityId, clock, weights, steps } = request;
    if (this.dead) {
      return Promise.reject(this.dead);
    }
    this.reload(cityId);
    const id = this.nextId++;
    return new Promise<WaypointPlan | null>((resolve, reject) => {
      this.pending.set(id, { kind: "waypoints", resolve, reject });
      this.post({ type: "waypoints", id, cityId, clock, weights, steps });
    });
  }

  dragStart(which: "start" | "dest"): void {
    this.post({ type: "drag:start", which });
  }

  dragMove(request: DragRequest): Promise<RouteReply | null> {
    const { cityId, clock, weights, anchor, moving, anchorSeconds } = request;
    return this.ask(cityId, (id) => ({
      type: "drag:move",
      id,
      cityId,
      clock,
      weights,
      anchor,
      moving,
      anchorSeconds,
    }));
  }

  dragEnd(): void {
    this.post({ type: "drag:end" });
  }

  reset(): void {
    this.post({ type: "reset" });
  }

  // Copied, not transferred: the page's graph keeps its own for the control's availability.
  familiar(cityId: string, field: FamiliarField | null): void {
    this.post({ type: "familiar", cityId, field });
  }

  private ask(
    cityId: string,
    build: (id: number) => RouterRequest,
  ): Promise<RouteReply | null> {
    if (this.dead) {
      return Promise.reject(this.dead);
    }
    this.reload(cityId);
    const id = this.nextId++;
    return new Promise<RouteReply | null>((resolve, reject) => {
      this.pending.set(id, { kind: "route", resolve, reject });
      this.post(build(id));
    });
  }

  private die(error: Error): void {
    this.dead = error;
    const waiting = [...this.pending.values()];
    this.pending.clear();
    this.loads.clear();
    for (const settle of waiting) {
      settle.reject(error);
    }
  }

  /** Sends a message with no reply, unless the worker has died. */
  post(request: RouterRequest): void {
    if (!this.dead) {
      this.port.postMessage(request);
    }
  }
}

let client: RouterClient | null = null;
// The legend's latest switches, held until a worker exists to hear them.
let pollenOff: string[] = [];

// Built on first use: the export prerenders these modules in node, where there is no Worker.
export function routerClient(): RouterClient {
  if (client === null) {
    client = new RouterClient();
    client.post({ type: "pollen", off: pollenOff });
  }
  return client;
}

/** Sets the trees the router leaves out of the pollen charge, every city's at once. */
export function setRouterPollenOff(off: Iterable<string>): void {
  pollenOff = [...off];
  client?.post({ type: "pollen", off: pollenOff });
}
