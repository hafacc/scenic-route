//! Share links in and out.

use scenic_core::link as engine;

use crate::records::LatLng;
use crate::trip::{Hills, Sun};

/// Where a link looks.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct LinkCamera {
    /// The center's latitude.
    pub lat: f64,
    /// The center's longitude.
    pub lng: f64,
    /// Tile zoom; MapLibre's is one less.
    pub tile_zoom: f64,
}

/// What a lens-mode link carries; None (or an empty list) where it leaves a setting to the reader.
#[derive(Debug, Clone, Default, PartialEq, uniffi::Record)]
pub struct LinkState {
    /// A manually set start.
    pub start: Option<LatLng>,
    /// The destination.
    pub dest: Option<LatLng>,
    /// A looked-up place left on the map.
    pub pin: Option<LatLng>,
    /// The lens id, a known one only.
    pub lens: Option<String>,
    /// The chosen card, by index.
    pub alt: Option<u32>,
    /// The sun switch.
    pub sun: Option<Sun>,
    /// The hills switch.
    pub hills: Option<Hills>,
    /// Whether ferries count.
    pub ferries: Option<bool>,
    /// Where to look.
    pub camera: Option<LinkCamera>,
    /// The region id.
    pub region: Option<String>,
    /// The pollen trees switched off; None where the link does not say, empty for all on.
    pub pollen_off: Option<Vec<String>>,
    /// Shared text to look up (`q=`).
    pub query: Option<String>,
}

impl From<engine::LinkState> for LinkState {
    fn from(state: engine::LinkState) -> Self {
        Self {
            start: state.start.map(Into::into),
            dest: state.dest.map(Into::into),
            pin: state.pin.map(Into::into),
            lens: state.lens,
            alt: state.alt,
            sun: state.sun.map(Into::into),
            hills: state.hills.map(Into::into),
            ferries: state.ferries,
            camera: state.camera.map(|camera| LinkCamera {
                lat: camera.center.lat,
                lng: camera.center.lng,
                tile_zoom: camera.tile_zoom,
            }),
            region: state.region,
            pollen_off: state.pollen_off,
            query: state.query,
        }
    }
}

impl From<LinkState> for engine::LinkState {
    fn from(state: LinkState) -> Self {
        Self {
            start: state.start.map(Into::into),
            dest: state.dest.map(Into::into),
            pin: state.pin.map(Into::into),
            lens: state.lens,
            alt: state.alt,
            sun: state.sun.map(Into::into),
            hills: state.hills.map(Into::into),
            ferries: state.ferries,
            camera: state.camera.map(|camera| engine::LinkCamera {
                center: scenic_core::LatLng {
                    lat: camera.lat,
                    lng: camera.lng,
                },
                tile_zoom: camera.tile_zoom,
            }),
            region: state.region,
            pollen_off: state.pollen_off,
            query: state.query,
        }
    }
}

/// The state a `https://scenic.hafa.cc/…#…` link carries; None for any other URL, or a link that
/// carries none.
#[uniffi::export]
pub fn decode_link(url: String) -> Option<LinkState> {
    engine::decode_link(&url).map(Into::into)
}

/// The share link for a state, byte for byte the web's; switches left None are the defaults, and
/// `prices_pollen` (the lens prices pollen) adds the trees switched off when a camera is set.
#[uniffi::export]
pub fn encode_link(state: LinkState, prices_pollen: bool) -> String {
    engine::encode_link(&state.into(), prices_pollen)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_reads_and_writes_through_the_records() {
        let link = "https://scenic.hafa.cc/#to=40.785091,-73.968285&lens=pollen&alt=1&sun=sun&hills=none&ferries=1&at=40.7128,-74.006,15.5&city=nyc&pollen-off=Quercus,unnamed";
        let state = decode_link(link.to_owned()).expect("a link");
        assert_eq!(state.hills, Some(Hills::None));
        assert_eq!(state.pollen_off.as_deref().map(<[String]>::len), Some(2));
        assert_eq!(encode_link(state, true), link);
        assert_eq!(decode_link("https://example.com/#to=1,2".to_owned()), None);
    }
}
