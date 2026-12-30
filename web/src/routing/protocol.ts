// Types only, so talking to the worker doesn't pull the cost model into the main bundle.

import type { Wind } from "../pollen/wind";
import type { Plan } from "./alternatives";
import type { RouteWeights } from "./cost";
import type { FamiliarField } from "./familiar";
import type { GraphIdentity } from "./graph";
import type { WindStats } from "./pollen-wind";
import type { RouteClock } from "./route-time";
import type { RouteResult, RouteStep } from "./search";
import type { Snap } from "./snap";
import type { WaypointPlan } from "./waypoints";

export interface RouteRequest {
  cityId: string;
  clock: RouteClock;
  weights: RouteWeights;
  start: Snap;
  dest: Snap;
  // The forecast wind for the departure's hour and the next two; only a plan pricing pollen reads it.
  wind?: (Wind | null)[];
}

/** A plan, and what leaning its pollen with the wind cost when it did. */
export type PlanReply = Plan & { wind?: WindStats };

export interface DragRequest {
  cityId: string;
  clock: RouteClock;
  weights: RouteWeights;
  anchor: Snap; // the endpoint being held, which the gesture's solver is rooted at
  moving: Snap; // the endpoint under the cursor
  // 0 for a dest drag; for a start drag, which solves backward, the drawn route's trip time
  anchorSeconds: number;
}

// Steps only: a result's stitched path would dwarf them on the wire.
export interface WaypointRequest {
  cityId: string;
  clock: RouteClock;
  weights: RouteWeights;
  steps: RouteStep[];
}

export type RouterRequest =
  // Cloned rather than refetched: the page has already downloaded them.
  | {
      type: "load";
      id: number;
      cityId: string;
      buffer: ArrayBuffer;
      identity: GraphIdentity;
    }
  // The page's feed pointer, so the worker need not read it again; null when the page could not.
  | { type: "feeds"; feeds: Readonly<Record<string, string>> | null }
  | ({ type: "route"; id: number } & RouteRequest)
  | { type: "drag:start"; which: "start" | "dest" }
  | ({ type: "drag:move"; id: number } & DragRequest)
  | { type: "drag:end" }
  // Drop the weight brackets, whose stale baseline would read an endpoint drop's route as unchanged.
  | { type: "reset" }
  // The page's walk history for one city, or null once the reader opts out or forgets.
  | { type: "familiar"; cityId: string; field: FamiliarField | null }
  // The pollen legend's switched-off trees, which every city's pollen charge leaves out.
  | { type: "pollen"; off: string[] }
  | { type: "plan"; id: number; request: RouteRequest }
  | ({ type: "waypoints"; id: number } & WaypointRequest);

export type RouterResponse =
  // Answered because a decode can fail for want of memory on a phone.
  | { type: "loaded"; id: number }
  // The core trapped and was restarted without its city, which the next request must load again.
  | { type: "lost" }
  | {
      type: "result";
      id: number;
      result: RouteResult | null;
      changed: boolean; // false when the path matches the previous search's route
      shadeRebuilt: boolean;
      shadeLost: boolean;
    }
  | { type: "stale"; id: number }
  | { type: "error"; id: number; message: string }
  // Sent early so the map can draw while the sweep runs; alternatives ride back with `done`.
  | { type: "preview"; id: number; result: RouteResult }
  | { type: "done"; id: number; plan: PlanReply }
  | { type: "waypoints"; id: number; plan: WaypointPlan };
