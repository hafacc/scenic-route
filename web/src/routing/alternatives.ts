// A trip's cards as the Rust core's planner returns them (crates/core/src/alternatives.rs).

import type { FactorKey } from "./factors";
import type { RouteResult } from "./search";

export interface PlannedRoute {
  result: RouteResult;
  // Absolute, not a share, so a trip spent mostly getting there earns only what it walks.
  scenicScore: number;
  // Null where nothing stands out, or where the lens asks for one factor: the UI ramps instead.
  colorFactor: FactorKey | null;
}

export interface Plan {
  routes: PlannedRoute[];
  bestByFactor: Partial<Record<FactorKey, number>>;
  searches: number;
  superseded: boolean;
  // The lens rides trains, but no subway timetable could be read, so these cards leave them out.
  transitMissing: boolean;
}
