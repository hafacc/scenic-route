// What a route's departure is keyed on, and whether the route must be re-costed as the clock moves.

/** The departure a route is costed at. */
export interface RouteClock {
  tick: number; // bumped once a minute, which is what the shade and ferry fields are keyed on
  dateMs: number; // the instant a search departs at
}

/**
 * The weights that tie a route to the clock. The page passes the five values alone, so a fresh
 * weights object doesn't resubscribe the clock.
 */
export interface RouteTimeInputs {
  shade: number;
  shelter: number;
  allowSheds: boolean;
  allowFerries: boolean;
  allowTransit: boolean;
}

/** Whether the route must be re-costed every tick: sun, sheds, sailings and trains move with the clock. */
export function followsRouteTime(weights: RouteTimeInputs): boolean {
  return (
    weights.shade !== 0 ||
    weights.shelter !== 0 ||
    !weights.allowSheds ||
    weights.allowFerries ||
    weights.allowTransit
  );
}
