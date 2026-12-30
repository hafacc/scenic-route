//! Landmarks, art and old businesses as the map's GeoJSON: a port of `pointFeatures` in
//! `web/src/map/points.ts`.

use crate::error::DecodeError;
use crate::overlay_json::{FeatureCollection, Property, shown_name};
use crate::pois::PoiSet;

/// Which named-point overlay a blob holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointOverlay {
    /// Designated landmarks, `landmarks/<region>.bin`.
    Landmarks,
    /// Public art, `art/<region>.bin`.
    Art,
    /// Legacy businesses, `legacy/<region>.bin`.
    Legacy,
}

impl PointOverlay {
    /// The four-byte tag its blob starts with.
    pub fn magic(self) -> &'static str {
        match self {
            Self::Landmarks => "LMRK",
            Self::Art => "ARTW",
            Self::Legacy => "LGCY",
        }
    }
}

/// A point blob's features: each point with its shown `name` and its `rank` in the file, which is
/// the order names are offered a place.
pub fn point_features(bytes: &[u8], overlay: PointOverlay) -> Result<Vec<u8>, DecodeError> {
    let PoiSet { lngs, lats, names } = PoiSet::decode(bytes, overlay.magic())?;
    let mut collection = FeatureCollection::new();
    for (rank, ((lng, lat), name)) in lngs.iter().zip(&lats).zip(&names).enumerate() {
        let name = shown_name(name);
        collection.point(
            *lng,
            *lat,
            &[
                ("name", Property::Text(&name)),
                ("rank", Property::Number(rank as f64)),
            ],
        );
    }
    Ok(collection.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    // One point blob: header, varint deltas, then each name as a u16 length and its bytes.
    fn blob(magic: &[u8; 4], points: &[(i32, i32, &str)]) -> Vec<u8> {
        let mut bytes = vec![0_u8; 40];
        bytes[..4].copy_from_slice(magic);
        bytes[6..8].copy_from_slice(&40_u16.to_le_bytes());
        bytes[8..12].copy_from_slice(&(points.len() as u32).to_le_bytes());
        bytes[16..24].copy_from_slice(&(-74.0_f64).to_le_bytes());
        bytes[24..32].copy_from_slice(&40.0_f64.to_le_bytes());
        bytes[32..40].copy_from_slice(&0.5_f64.to_le_bytes());
        let mut last = (0, 0);
        for &(x, y, _) in points {
            for delta in [x - last.0, y - last.1] {
                bytes.push(((delta << 1) ^ (delta >> 31)) as u8);
            }
            last = (x, y);
        }
        for &(_, _, name) in points {
            bytes.extend_from_slice(&(name.len() as u16).to_le_bytes());
            bytes.extend_from_slice(name.as_bytes());
        }
        bytes
    }

    #[test]
    fn points_carry_their_name_and_rank() {
        let bytes = blob(b"LGCY", &[(2, 4, "Katz's"), (1, 1, "")]);
        let json = point_features(&bytes, PointOverlay::Legacy).expect("decoded");
        let value: serde_json::Value = serde_json::from_slice(&json).expect("JSON");
        let point: [f64; 2] =
            serde_json::from_value(value["features"][0]["geometry"]["coordinates"].clone())
                .expect("a point");
        assert_eq!(point, [-73.0, 42.0]);
        assert_eq!(
            value["features"][1]["properties"],
            serde_json::json!({ "name": "", "rank": 1 })
        );
        assert_eq!(
            point_features(&bytes, PointOverlay::Art),
            Err(DecodeError::BadMagic { expected: "ARTW" })
        );
        assert!(point_features(&bytes[..bytes.len() - 1], PointOverlay::Legacy).is_err());
    }
}
