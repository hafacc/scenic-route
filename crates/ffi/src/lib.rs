//! The scenic-route core exported through UniFFI to the iOS and Android apps.
//!
//! [`CityRouter`] is the entry point: open a city from the file paths the app has stored, snap a
//! trip's ends with [`CityRouter::snap`], then answer the same requests the web's routing worker
//! does, one call each: [`CityRouter::plan`] for route cards, [`CityRouter::route`] for one route
//! through the slider cache, [`CityRouter::drag_move`] per drag frame and
//! [`CityRouter::waypoints`] for Google Maps pins.
//!
//! Every call is synchronous and can take a second or more on a phone, so the apps call it off
//! the main thread. A router serves one call at a time; concurrent calls wait their turn.
//!
//! The records here mirror the core's types field for field, with indexes as `u32` and edges
//! named by number, since UniFFI carries neither `usize` nor references.

#![warn(missing_docs)]

mod city;
mod error;
mod records;

pub use city::{CityFiles, CityRouter, PollenFiles};
pub use error::ScenicError;
pub use records::*;

uniffi::setup_scaffolding!();

/// The routing graph format version this core reads (`GRPH`).
#[uniffi::export]
pub fn graph_format_version() -> u32 {
    scenic_core::FORMAT_VERSION
}
