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
//!
//! For the map, [`draw_wash`] colors the baked value tiles as the web's tile worker does (canopy
//! through [`canopy_ramp`], cut by [`Cut`]) and [`encode_png`] hands the result to MapLibre;
//! [`DataIndex`] says where each data file lives. [`decode_street_chunk`] reads the sidewalks the
//! washes are drawn along and [`encode_vector_tile`] writes device-made vector tiles.
//! [`Trees`] and [`TreeCover`] make the tree-dot and tree-cover vector tiles the web's tile worker
//! and stroke grid make.
//! The device's walks: [`WalkMatcher`] turns location fixes into the streets walked, [`record_walk`]
//! counts each into its [`WalkRecord`], and [`heat_lines`] and [`heat_alpha`] draw them.
//! The GeoJSON overlays are FeatureCollections built as the web builds them for MapLibre:
//! [`point_features`], [`area_features`], [`ferry_features`], [`subway_line_features`] and
//! [`station_features`], with [`station_bullets`] listing the route bullets the station layers
//! name.

#![warn(missing_docs)]
#![warn(rustdoc::all)]

mod alternatives;
mod api;
mod area_features;
mod bytes;
mod calendar;
pub mod cards;
mod chain;
mod commercial;
mod cost;
mod data;
mod directions;
mod error;
mod familiar;
mod ferry;
mod genus;
mod google_maps;
mod graph;
mod js;
mod lanes;
pub mod lens;
mod line_colors;
mod line_features;
pub mod link;
mod mvt;
pub mod nav_progress;
mod overlay_json;
mod phenology;
mod place_addresses;
mod place_dictionary;
mod place_display;
mod place_format;
mod place_index;
mod place_reverse;
#[cfg(test)]
mod place_test_files;
mod png;
mod point_features;
mod pois;
mod pollen;
mod pollen_wash;
mod pollen_wind;
mod polylines;
mod raster;
mod route_cache;
pub mod route_drawing;
mod router;
mod schedule;
mod search;
mod shade;
mod shed_strokes;
mod sheds;
mod snap;
mod spline;
mod stepwise;
pub mod store_policy;
mod street_names;
mod street_score;
mod streets;
mod subway_features;
mod sun;
#[cfg(any(test, feature = "test-graph"))]
#[doc(hidden)]
pub mod test_graph;
#[cfg(test)]
mod tests;
mod transit;
mod tree_cover;
mod tree_cover_lines;
mod tree_dots;
mod walk;
mod walk_gaps;
mod walk_heat;
mod walk_joins;
mod walk_tracker;
mod wash;
mod waypoints;
mod wind_forecast;

pub use alternatives::{DIFFERENT_METERS, FIXED_FACTORS, Plan, PlannedRoute};
pub use api::{DragRequest, RouteReply, RouteRequest};
pub use area_features::area_features;
pub use calendar::LocalClock;
pub use chain::{Chain, Step, chain_paths};
pub use commercial::{
    BAND_OPACITY, commercial_band_width, commercial_color, commercial_margin, commercial_segments,
    draw_commercial,
};
pub use cost::{
    DISCOUNT_FACTORS, EdgeSeconds, Factor, Network, PENALTY_FACTORS, RouteFields, Weights,
};
pub use data::{DATA_GENERATION, DATA_HOST, DataIndex, data_index_urls, unit_of};
pub use directions::{
    DirectionsOptions, Door, LineBullet, Maneuver, ManeuverKind, SHOWN_WAIT_MINUTES, StationAction,
    Turn, build_directions, duration_minutes, format_change_time, format_distance, format_duration,
    wait_minutes,
};
pub use error::DecodeError;
pub use familiar::{
    FORGOTTEN_WEIGHT, FamiliarField, WALK_KEEP_MS, WalkRecord, familiar_byte, familiarity,
    record_walk,
};
pub use ferry::{FerrySchedule, FerryTimetable, Sailing};
pub use genus::{
    ALL_GENERA, GENUS_COUNT, GENUS_LAYERS, GENUS_MAX_NATIVE_ZOOM, GENUS_MIN_STREET_ZOOM,
    GENUS_MIN_ZOOM, GENUS_PALETTE, OTHER_GENUS_ID, draw_genus,
};
pub use google_maps::{google_maps_transit_url, google_maps_walking_url};
pub use graph::{DoorStreet, EdgeKind, FORMAT_VERSION, Graph, GraphIdentity, Side, TransitRoute};
pub use line_colors::LineColors;
pub use line_features::ferry_features;
pub use mvt::{
    TagValue, TileFeature, TileTags, VECTOR_EXTENT, encode_vector_tile, project_x, project_y,
    tile_units,
};
pub use place_display::{
    MAX_PLACE_ROWS, PlaceRow, RowGlyph, SharedDestination, local_display_name, place_rows,
    resolve_shared, resolve_shared_with, reverse_label, shared_destination_text, shared_queries,
};
pub use place_format::{HouseNumber, PlaceKind, normalize_text, tokenize};
pub use place_index::{DEFAULT_LIMIT, PlaceHit, PlaceIndex};
pub use place_reverse::{ReverseHit, ReverseKind};
pub use png::encode_png;
pub use point_features::{PointOverlay, point_features};
pub use pois::{PassedPoi, PoiKind, PoiSet, PoiSource, passed_pois};
pub use pollen::{
    BloomPhase, OTHER_SLOT as POLLEN_OTHER_SLOT, PollenSlot, SLOTS as POLLEN_SLOTS,
    UNNAMED_KEY as POLLEN_UNNAMED_KEY, bloom_phase, day_of_year, pollen_levels, slot_season,
};
pub use pollen::{
    PollenFeed, PollenField, PollenIndex, PollenInputs, PollenTable, PollenWind, gunzip,
};
pub use pollen_wash::{
    POLLEN_LAYERS, POLLEN_MAX_NATIVE_ZOOM, POLLEN_MIN_ZOOM, PollenLook,
    UNNAMED_COLOR as POLLEN_UNNAMED_COLOR, draw_pollen, pollen_cut, slot_colors,
};
pub use pollen_wind::{NEAR_METERS, TileLoader, Wind, WindStats, tail_weight};
pub use route_cache::CachedRoute;
pub use router::{
    CityConfig, CityFeeds, DragEnd, PlanReply, PrepareReport, Router, ShadeBinLoader, ShadeInputs,
    WindRequest,
};
pub use search::{FerryLeg, PricedSeconds, RouteFactors, RouteResult, RouteStep, TransitLeg};
pub use shade::{ShadeBins, ShadeField};
pub use shed_strokes::{CORNER_REACH_METERS, shed_strokes_geojson};
pub use sheds::{ShedField, ShedHistory, StandingSpan, shed_day_of, standing_sheds};
pub use snap::{LatLng, Snap, SnapFailure, SnapIndex, haversine_meters};
pub use street_names::prettify_street_name;
pub use street_score::{LEVEL_BITS, STREET_LEVELS, sidewalk_margin, street_width};
pub use streets::{STREET_CHUNK_ZOOM, StreetSegment, chunks_around, decode_street_chunk};
pub use subway_features::{
    BULLET_DIAMETER_PX, BULLET_FONT_WEIGHT, BULLET_OUTLINE_PX, Bullet, BulletImage, BulletLabel,
    Subway, station_bullets, station_features, subway_line_features,
};
pub use transit::{Departure, TransitSchedule, TransitTimetable};
pub use tree_cover::{
    TREE_COVER_MAX_NATIVE_ZOOM, TREE_COVER_MIN_ZOOM, tree_cover_color, tree_cover_opacity,
    tree_cover_ramp,
};
pub use tree_cover_lines::{
    CanopyRuns, STROKES_SOURCE_LAYER, TREE_COVER_LEVEL, TreeCover, encode_tree_cover,
    tree_cover_reach,
};
pub use tree_dots::{TREE_DOTS_LEVEL, TREE_DOTS_SOURCE_LAYER, Trees, encode_tree_dots};
pub use walk_gaps::{WalkGaps, crossed};
pub use walk_heat::{
    HEAT_TILE_SIZE, HeatLine, heat_alpha, heat_lines, heat_radius, walk_color, walk_ramp,
};
pub use walk_joins::join_walks;
pub use walk_tracker::{WalkFix, WalkMatcher, WalkTracker};
pub use wash::{
    CANOPY_MAX_NATIVE_ZOOM, CANOPY_MIN_ZOOM, Channel, Cut, Ramp, TILE_SIZE, Theme, TileId,
    canopy_ramp, decode_webp, draw_wash, tile_overlaps,
};
pub use waypoints::{MAX_WAYPOINTS, Waypoint, WaypointPlan};
pub use wind_forecast::{
    WIND_POINTS, WindForecast, WindPoint, expand_valid_time, nearest_point, wind_line,
};
