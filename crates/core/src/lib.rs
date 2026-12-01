//! The scenic-route core: file formats and the router, shared by the native apps and the web.
//!
//! Pure Rust with no platform code, network or file system: callers hand it bytes and get values
//! back. The web runs it in its routing worker through WebAssembly (`crates/wasm`); `tests/golden.rs`
//! checks it against the golden routes in `shared/fixtures/routes/`, its own regression fixtures.
//!
//! The usual flow: decode a [`Graph`] and the city's feeds from bytes, build a [`Router`],
//! [`SnapIndex`] the graph to place the trip's ends, then answer the worker's requests:
//! [`Router::plan`] for route cards, [`Router::answer_route`] for one route through the slider
//! cache, [`Router::answer_drag`] per drag frame and [`Router::answer_waypoints`] for Google pins.
//! Lower down, [`Router::prepare`] builds a departure's fields and [`Router::search`] runs one A*.

#![warn(missing_docs)]
#![warn(rustdoc::all)]

mod alternatives;
mod api;
mod bytes;
mod calendar;
mod cost;
mod directions;
mod error;
mod familiar;
mod ferry;
mod graph;
mod js;
mod phenology;
mod pois;
mod pollen;
mod pollen_wind;
mod route_cache;
mod router;
mod schedule;
mod search;
mod shade;
mod sheds;
mod snap;
mod stepwise;
mod street_names;
mod sun;
#[cfg(test)]
mod test_graph;
#[cfg(test)]
mod tests;
mod transit;
mod walk;
mod waypoints;

pub use alternatives::{DIFFERENT_METERS, FIXED_FACTORS, Plan, PlannedRoute};
pub use api::{DragRequest, RouteReply, RouteRequest};
pub use calendar::LocalClock;
pub use cost::{
    DISCOUNT_FACTORS, EdgeSeconds, Factor, Network, PENALTY_FACTORS, RouteFields, Weights,
};
pub use directions::{
    DirectionsOptions, Door, LineBullet, Maneuver, ManeuverKind, SHOWN_WAIT_MINUTES, StationAction,
    Turn, build_directions, duration_minutes, format_change_time, format_distance, format_duration,
    wait_minutes,
};
pub use error::DecodeError;
pub use familiar::{FamiliarField, WalkRecord, familiarity};
pub use ferry::{FerrySchedule, FerryTimetable, Sailing};
pub use graph::{DoorStreet, EdgeKind, FORMAT_VERSION, Graph, GraphIdentity, Side, TransitRoute};
pub use pois::{PassedPoi, PoiKind, PoiSet, PoiSource, passed_pois};
pub use pollen::{
    PollenFeed, PollenField, PollenIndex, PollenInputs, PollenTable, PollenWind, gunzip,
};
pub use pollen_wind::{NEAR_METERS, TileLoader, Wind, WindStats, tail_weight};
pub use route_cache::CachedRoute;
pub use router::{
    CityConfig, CityFeeds, DragEnd, PlanReply, PrepareReport, Router, ShadeBinLoader, ShadeInputs,
    WindRequest,
};
pub use search::{FerryLeg, PricedSeconds, RouteFactors, RouteResult, RouteStep, TransitLeg};
pub use shade::{ShadeBins, ShadeField};
pub use sheds::{ShedField, ShedHistory};
pub use snap::{LatLng, Snap, SnapFailure, SnapIndex, haversine_meters};
pub use street_names::prettify_street_name;
pub use transit::{Departure, TransitSchedule, TransitTimetable};
pub use waypoints::{MAX_WAYPOINTS, Waypoint, WaypointPlan};
