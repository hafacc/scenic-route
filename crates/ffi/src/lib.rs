//! The scenic-route core exported through UniFFI to the iOS and Android apps.
//!
//! [`CityRouter`] is the entry point. The apps open a region with [`CityRouter::open`] over the
//! [`Store`] and plan a lens trip in one call, [`CityRouter::plan_trip`], whose [`Trip`] gives the
//! cards, the route's map features, a card's directions, live progress and its Google Maps link;
//! [`decode_link`] and [`encode_link`] read and write share links. A router made with
//! [`CityRouter::new`] from file paths answers the web worker's requests one call each, for the
//! golden tests.
//!
//! [`Overlays`] draws and gathers every overlay the map shows, from data files the app reads
//! through its [`DataFiles`]; [`DataIndex`] says where each data file lives.
//!
//! [`Walks`] keeps the streets this device has walked, in one file on the phone: the apps log
//! location fixes and settle them onto the region's graph, then hand the walks to
//! [`Overlays::set_walks`] for the History layer and [`CityRouter::set_walks`] for routes that
//! prefer familiar streets or new ones.
//!
//! [`PlaceSearch`] answers a region's search fields, names dropped pins and resolves shared texts
//! from the region's place index, read through the [`Store`].
//!
//! Every call is synchronous and can take a second or more on a phone, so the apps call it off
//! the main thread. A router serves one call at a time; concurrent calls wait their turn.
//!
//! The records here mirror the core's types field for field, with indexes as `u32` and edges
//! named by number, since UniFFI carries neither `usize` nor references.

#![warn(missing_docs)]

mod city;
mod data;
mod error;
mod link;
mod overlays;
mod places;
#[cfg(test)]
mod public_store;
mod records;
mod store;
mod trip;
mod walks;

pub use city::{CityFiles, CityRouter, PollenFiles};
pub use data::{DataIndex, data_generation, data_index_urls};
pub use error::{ScenicError, TripEnd};
pub use link::{LinkCamera, LinkState, decode_link, encode_link};
pub use overlays::{
    DataFiles, GenusRow, Overlays, PollenPhase, PollenRow, RegionBounds, RegionInfo, WindPoint,
    overlay_sources, wind_points,
};
pub use places::{PlaceRow, PlaceSearch, RowGlyph, SharedDestination};
pub use records::*;
pub use store::{
    CancelListener, DownloadCancel, DownloadItem, HttpReply, ProgressListener, RegionDownload,
    Store, StoreStatus, StoreUsage, Transport,
};
pub use trip::{
    CardChip, CardLeg, DirectionRow, Door, Familiar, Hills, LinePill, ManeuverKind, PlanListener,
    RouteCard, StationAction, Sun, Toggles, Trip, TripProgress, TripRequest, Turn, lens_weights,
};
pub use walks::{WalkFix, WalkSettle, Walks, WalksListener};

uniffi::setup_scaffolding!();

/// The routing graph format version this core reads (`GRPH`).
#[uniffi::export]
pub fn graph_format_version() -> u32 {
    scenic_core::FORMAT_VERSION
}
