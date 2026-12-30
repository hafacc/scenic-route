// A route as the Rust core returns it (crates/wasm/src/wire.rs).

import type { EdgeKind, RoutingGraph, SideLabel, TransitRoute } from "./graph";
import type { Snap } from "./snap";

// The node a step sets off from.
export function stepFrom(graph: RoutingGraph, step: RouteStep): number {
  return step.forward ? graph.edgeNodeA[step.edge] : graph.edgeNodeB[step.edge];
}

export interface RouteStep {
  edge: number;
  forward: boolean; // traveled a -> b?
  kind: EdgeKind;
  side: SideLabel; // the stored side of the sidewalk (null for crossings/links/paths), not travel-flipped
  name: string | null; // the edge's street name, unprettified, or null
  cover: number; // 0..1, this edge's cover
  lengthMeters: number; // walked length; partial on the end edges
}

// Shares of the whole trip's time; `shade` is the sunlit part; rides and boats count as sheltered.
export interface RouteFactors {
  tree: number;
  shade: number; // sun exposure, not shade — see above
  landmark: number;
  art: number;
  highway: number;
  hill: number;
  commercial: number;
  industrial: number;
  historic: number;
  bridge: number; // the share of the walk that crosses open water on a bridge deck
  shelter: number; // what is overhead in the rain: the decked share plus the crowns over the rest
  ferry: number; // the share of the trip spent on the boat itself, the pier wait excluded
  pollen: number; // the walk's pollen charge, as the cost multiplier prices it
}

// Attribute-seconds as the cost multiplier prices them, where the chip reads otherwise or not at all.
export interface PricedSeconds {
  shade: number; // signed, sun positive
  hill: number;
  familiar: number;
}

export interface TransitLeg {
  route: TransitRoute | null;
  boardStation: string | null;
  alightStation: string | null;
  stops: number;
  waitSeconds: number; // the platform wait plus the boarding constant
  rideSeconds: number;
  // Null with no timetable loaded, which is also a route that could not have boarded at all.
  departureSeconds: number | null;
}

// `ridesBefore` counts trains ridden before this boat, which puts it in trip order beside them.
export interface FerryLeg {
  route: string | null;
  waitSeconds: number;
  crossingSeconds: number; // with no timetable, the baked figure, which fuses in an average wait
  ridesBefore: number;
  hops: number; // the ferry steps this boat covers, so the directions split the trip exactly as this does
  // Null with no timetable, where no one sailing was costed.
  departureSeconds: number | null;
}

export interface RouteResult {
  path: { lats: Float64Array; lngs: Float64Array }; // stitched, end-edge partials trimmed at the snaps
  steps: RouteStep[];
  lengthMeters: number; // total trip distance, walking plus ferry and ride spans (nav-progress and the path rely on it)
  walkMeters: number; // walking-only distance, ferry and transit spans excluded — the mileage the summary shows
  travelSeconds: number; // reported ETA: sum of undiscounted raw seconds over the chosen steps
  // The platform wait and boarding plus every ride; 0 for a route that never gets on a train.
  transitSeconds: number;
  // Built here because only the search's clock knows which departure was caught.
  rides: TransitLeg[];
  // Built here for the same reason as `rides`: only the search's clock knows the pier wait.
  ferries: FerryLeg[];
  factors: RouteFactors; // each scenic attribute's share of the trip's time
  // The walked share, familiarity-weighted; this device's own, so kept out of the scenic factors.
  familiar: number;
  // The walked share under scaffolding, which a lens that avoids it still has to pass.
  sheds: number;
  // Undivided attribute-seconds, which a card's absolute scenic score is summed from.
  factorSeconds: RouteFactors;
  pricedSeconds: PricedSeconds;
  start: Snap;
  dest: Snap;
}
