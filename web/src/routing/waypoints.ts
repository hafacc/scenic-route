// The Google Maps pins the Rust core picks along a route (crates/core/src/waypoints.rs).

export interface Waypoint {
  lat: number;
  lng: number;
}

export interface WaypointPlan {
  waypoints: Waypoint[]; // the pinned points, in route order
  lostSeconds: number; // effective seconds of scenic value the approximation gives up
  candidateCount: number; // corners the choice was made over, for diagnostics
  // A walking router handed the stations would walk between them, so Google gets the ends in transit mode.
  rides: boolean;
}
