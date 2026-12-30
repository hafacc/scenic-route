//! Tree dots: every inventoried tree as a vector-tile point carrying its genus and crown.
//!
//! A port of `web/src/tiles/tree-dots.ts`: the TREE v3 reader (the tiler's `binfmt.rs`) and the
//! level-13 encoder, which the style draws as a disc at the crown's size over the genus wash.

use std::collections::HashMap;

use crate::mvt::{TagValue, TileFeature, VECTOR_EXTENT, encode_vector_tile, tile_units};
use crate::street_score::{center_lat, px_at_z0, unproject_lat, unproject_lng};
use crate::{DecodeError, TileId};

/// The one tile level the trees are encoded at; MapLibre redraws it at every deeper zoom.
pub const TREE_DOTS_LEVEL: u32 = 13;

/// The source layer the trees are written into.
pub const TREE_DOTS_SOURCE_LAYER: &str = "trees";

const TREE_MAGIC: &[u8; 4] = b"TREE";
const TREE_FORMAT: u16 = 3;
const HEADER_BYTES: usize = 40;
const DECIMETERS_PER_METER: f64 = 10.0;
// About 440 m buckets.
const CELL_DEGREES: f64 = 0.004;
const TILE_PIXELS: f64 = 256.0;

/// A region's street trees, bucketed for a tile to find its own.
#[derive(Clone, Debug)]
pub struct Trees {
    lngs: Vec<f64>,
    lats: Vec<f64>,
    // Crown radius in meters, kept at single precision as the web keeps it.
    crowns: Vec<f32>,
    genus: Vec<u8>,
    buckets: HashMap<(i64, i64), Vec<u32>>,
}

const TRUNCATED: DecodeError = DecodeError::Truncated { what: "tree file" };

fn field<const SIZE: usize>(bytes: &[u8], offset: usize) -> Result<[u8; SIZE], DecodeError> {
    bytes
        .get(offset..offset + SIZE)
        .and_then(|slice| slice.try_into().ok())
        .ok_or(TRUNCATED)
}

// The tiler's zigzag LEB128, as the web reads it.
fn read_varint(bytes: &[u8], offset: &mut usize) -> Result<i64, DecodeError> {
    let mut value: u64 = 0;
    let mut shift = 0;
    loop {
        let byte = *bytes.get(*offset).ok_or(TRUNCATED)?;
        *offset += 1;
        if shift >= 63 {
            return Err(DecodeError::Invalid(
                "a tree file varint runs past 63 bits".to_owned(),
            ));
        }
        value |= u64::from(byte & 0x7f) << shift;
        shift += 7;
        if byte & 0x80 == 0 {
            break;
        }
    }
    Ok(((value >> 1) as i64) ^ -((value & 1) as i64))
}

fn cell_of(lng: f64, lat: f64) -> (i64, i64) {
    (
        (lng / CELL_DEGREES).floor() as i64,
        (lat / CELL_DEGREES).floor() as i64,
    )
}

impl Trees {
    /// Decodes a TREE v3 file (`trees/<region>.bin`).
    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        if bytes.get(..4) != Some(TREE_MAGIC.as_slice()) {
            return Err(DecodeError::BadMagic { expected: "TREE" });
        }
        let version = u16::from_le_bytes(field(bytes, 4)?);
        if version != TREE_FORMAT {
            return Err(DecodeError::UnsupportedVersion {
                format: "tree file",
                found: u32::from(version),
                supported: u32::from(TREE_FORMAT),
            });
        }
        if bytes.len() < HEADER_BYTES {
            return Err(TRUNCATED);
        }
        let count = u32::from_le_bytes(field(bytes, 8)?) as usize;
        let origin_lng = f64::from_le_bytes(field(bytes, 16)?);
        let origin_lat = f64::from_le_bytes(field(bytes, 24)?);
        let scale = f64::from_le_bytes(field(bytes, 32)?);
        let mut offset = usize::from(u16::from_le_bytes(field(bytes, 6)?));
        // Each tree takes at least two varint bytes, a crown byte and a genus byte.
        if count > bytes.len() / 4 {
            return Err(TRUNCATED);
        }
        let mut lngs = Vec::with_capacity(count);
        let mut lats = Vec::with_capacity(count);
        let (mut quantized_x, mut quantized_y) = (0_i64, 0_i64);
        for _ in 0..count {
            quantized_x += read_varint(bytes, &mut offset)?;
            quantized_y += read_varint(bytes, &mut offset)?;
            lngs.push(origin_lng + quantized_x as f64 * scale);
            lats.push(origin_lat + quantized_y as f64 * scale);
        }
        let crowns = bytes
            .get(offset..offset + count)
            .ok_or(TRUNCATED)?
            .iter()
            .map(|&byte| (f64::from(byte) / DECIMETERS_PER_METER) as f32)
            .collect();
        offset += count;
        let genus = bytes.get(offset..offset + count).ok_or(TRUNCATED)?.to_vec();
        let mut buckets: HashMap<(i64, i64), Vec<u32>> = HashMap::new();
        for (tree, (&lng, &lat)) in lngs.iter().zip(&lats).enumerate() {
            buckets
                .entry(cell_of(lng, lat))
                .or_default()
                .push(tree as u32);
        }
        Ok(Self {
            lngs,
            lats,
            crowns,
            genus,
            buckets,
        })
    }

    /// How many trees there are.
    pub fn len(&self) -> usize {
        self.lngs.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.lngs.is_empty()
    }

    /// The features of the trees inside `tile`, one point each tagged with its `genus` (0..11) and
    /// its crown's `radius-z0` in px at tile zoom 0; see [`encode_tree_dots`].
    pub fn features(&self, tile: TileId) -> Vec<TileFeature> {
        let origin_x = f64::from(tile.x) * TILE_PIXELS;
        let origin_y = f64::from(tile.y) * TILE_PIXELS;
        let (west, north) = (
            unproject_lng(origin_x, tile.z),
            unproject_lat(origin_y, tile.z),
        );
        let (east, south) = (
            unproject_lng(origin_x + TILE_PIXELS, tile.z),
            unproject_lat(origin_y + TILE_PIXELS, tile.z),
        );
        let radius_per_meter = px_at_z0(1.0, center_lat(tile));
        let (first_x, first_y) = cell_of(west, south);
        let (last_x, last_y) = cell_of(east, north);
        let extent = VECTOR_EXTENT as i32;
        let mut features = Vec::new();
        for cell_x in first_x..=last_x {
            for cell_y in first_y..=last_y {
                for &tree in self.buckets.get(&(cell_x, cell_y)).into_iter().flatten() {
                    let tree = tree as usize;
                    let point = tile_units(tile, self.lngs[tree], self.lats[tree]);
                    if (0..extent).contains(&point[0]) && (0..extent).contains(&point[1]) {
                        features.push(TileFeature::Point {
                            point,
                            tags: vec![
                                (
                                    "genus".to_owned(),
                                    TagValue::Number(f64::from(self.genus[tree])),
                                ),
                                (
                                    "radius-z0".to_owned(),
                                    TagValue::Number(
                                        f64::from(self.crowns[tree]) * radius_per_meter,
                                    ),
                                ),
                            ],
                        });
                    }
                }
            }
        }
        features
    }
}

/// Encodes the trees inside `tile` as one vector tile; MapLibre draws each disc whole across the
/// tile's edge.
pub fn encode_tree_dots(trees: &[&Trees], tile: TileId) -> Vec<u8> {
    let features: Vec<TileFeature> = trees
        .iter()
        .flat_map(|trees| trees.features(tile))
        .collect();
    encode_vector_tile(&[(TREE_DOTS_SOURCE_LAYER, &features)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn varint(out: &mut Vec<u8>, value: i64) {
        let mut zigzag = ((value << 1) ^ (value >> 63)) as u64;
        while zigzag >= 0x80 {
            out.push((zigzag as u8 & 0x7f) | 0x80);
            zigzag >>= 7;
        }
        out.push(zigzag as u8);
    }

    // Two trees in Midtown: a 4.5 m maple and a 1 m "Other" a little east.
    fn synthetic() -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"TREE");
        bytes.extend_from_slice(&3_u16.to_le_bytes());
        bytes.extend_from_slice(&(HEADER_BYTES as u16).to_le_bytes());
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&(-73.99_f64).to_le_bytes());
        bytes.extend_from_slice(&40.75_f64.to_le_bytes());
        bytes.extend_from_slice(&1e-6_f64.to_le_bytes());
        for delta in [100, 200, 300, -50] {
            varint(&mut bytes, delta);
        }
        bytes.extend_from_slice(&[45, 10, 2, 11]);
        bytes
    }

    #[test]
    fn a_synthetic_file_reads_and_encodes() {
        let trees = Trees::decode(&synthetic()).expect("trees");
        assert_eq!(trees.len(), 2);
        assert_eq!(trees.crowns, vec![4.5, 1.0]);
        let tile = TileId {
            z: 13,
            x: 2412,
            y: 3078,
        };
        let features = trees.features(tile);
        assert_eq!(features.len(), 2);
        let TileFeature::Point { tags, .. } = &features[0] else {
            panic!("a point");
        };
        assert_eq!(tags[0], ("genus".to_owned(), TagValue::Number(2.0)));
        let far = TileId {
            z: 13,
            x: 2400,
            y: 3078,
        };
        assert!(trees.features(far).is_empty());
    }

    #[test]
    fn bad_bytes_are_refused() {
        let mut wrong = synthetic();
        wrong[0] = b'X';
        assert!(matches!(
            Trees::decode(&wrong),
            Err(DecodeError::BadMagic { .. })
        ));
        let whole = synthetic();
        assert_eq!(
            Trees::decode(&whole[..whole.len() - 1]).err(),
            Some(TRUNCATED)
        );
    }
}
