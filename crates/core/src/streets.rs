//! Street chunks: the sidewalks and paths of one z12 tile, with each side's tree cover.
//!
//! A port of `web/src/streets/chunk.ts` (the STCK v4 layout is in `web/scripts/README.md`) and of
//! `chunksAround` in `web/src/tiles/street-score.ts`, which names the chunks a map tile reads.

use crate::{DecodeError, TileId};

const CHUNK_MAGIC: &[u8; 4] = b"STCK";
const CHUNK_FORMAT: u32 = 4;
const HEADER_BYTES: usize = 40;
// Density bytes per vertex: left sidewalk then right, interleaved.
const SIDES: usize = 2;
const METERS_PER_DECIMETER: f64 = 0.1;

/// The zoom street chunks are filed at: one chunk per z12 tile.
pub const STREET_CHUNK_ZOOM: u32 = 12;

/// One sidewalk or path of a street chunk.
#[derive(Clone, Debug, PartialEq)]
pub struct StreetSegment {
    /// Each vertex's longitude.
    pub lngs: Vec<f64>,
    /// Each vertex's latitude.
    pub lats: Vec<f64>,
    /// Two bytes per vertex, the left side's then the right's: 0..255 for a covered fraction of
    /// 0..1. A segment with no offset repeats the value.
    pub densities: Vec<u8>,
    /// How far the sidewalk sits off the street's centerline, in meters; zero for a path or
    /// boardwalk, which is itself the walking surface.
    pub offset_meters: f64,
    /// In a component the routing graph dropped, so drawing it would offer an unroutable walk.
    pub stranded: bool,
}

const TRUNCATED: DecodeError = DecodeError::Truncated {
    what: "street chunk",
};

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16, DecodeError> {
    let field = bytes.get(offset..offset + 2).ok_or(TRUNCATED)?;
    Ok(u16::from_le_bytes([field[0], field[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, DecodeError> {
    let field = bytes.get(offset..offset + 4).ok_or(TRUNCATED)?;
    Ok(u32::from_le_bytes(field.try_into().map_err(|_| TRUNCATED)?))
}

fn read_f64(bytes: &[u8], offset: usize) -> Result<f64, DecodeError> {
    let field = bytes.get(offset..offset + 8).ok_or(TRUNCATED)?;
    Ok(f64::from_le_bytes(field.try_into().map_err(|_| TRUNCATED)?))
}

// A zigzag varint of at most 32 bits, as the web reads it.
fn read_varint(bytes: &[u8], offset: &mut usize) -> Result<i32, DecodeError> {
    let mut value: u32 = 0;
    let mut shift = 0;
    loop {
        let byte = *bytes.get(*offset).ok_or(TRUNCATED)?;
        *offset += 1;
        if shift >= 32 {
            return Err(DecodeError::Invalid(
                "a street chunk varint runs past 32 bits".to_owned(),
            ));
        }
        value |= u32::from(byte & 0x7f) << shift;
        shift += 7;
        if byte & 0x80 == 0 {
            break;
        }
    }
    Ok(((value >> 1) as i32) ^ -((value & 1) as i32))
}

/// Decodes one STCK v4 street chunk.
pub fn decode_street_chunk(bytes: &[u8]) -> Result<Vec<StreetSegment>, DecodeError> {
    if bytes.get(..4) != Some(CHUNK_MAGIC.as_slice()) {
        return Err(DecodeError::BadMagic { expected: "STCK" });
    }
    let version = u32::from(read_u16(bytes, 4)?);
    if version != CHUNK_FORMAT {
        return Err(DecodeError::UnsupportedVersion {
            format: "street chunk",
            found: version,
            supported: CHUNK_FORMAT,
        });
    }
    if bytes.len() < HEADER_BYTES {
        return Err(TRUNCATED);
    }
    let count = read_u32(bytes, 8)? as usize;
    let stranded_offset = read_u32(bytes, 12)? as usize;
    if stranded_offset + count.div_ceil(8) > bytes.len() {
        return Err(TRUNCATED);
    }
    let origin_lng = read_f64(bytes, 16)?;
    let origin_lat = read_f64(bytes, 24)?;
    let scale = read_f64(bytes, 32)?;
    let mut offset = usize::from(read_u16(bytes, 6)?);

    let mut segments = Vec::with_capacity(count);
    for segment in 0..count {
        let vertices = usize::from(read_u16(bytes, offset)?);
        let offset_meters =
            f64::from(*bytes.get(offset + 2).ok_or(TRUNCATED)?) * METERS_PER_DECIMETER;
        offset += 3;
        let mut lngs = Vec::with_capacity(vertices);
        let mut lats = Vec::with_capacity(vertices);
        let mut quantized_x: i64 = 0;
        let mut quantized_y: i64 = 0;
        for _ in 0..vertices {
            quantized_x += i64::from(read_varint(bytes, &mut offset)?);
            quantized_y += i64::from(read_varint(bytes, &mut offset)?);
            lngs.push(origin_lng + quantized_x as f64 * scale);
            lats.push(origin_lat + quantized_y as f64 * scale);
        }
        let densities = bytes
            .get(offset..offset + SIDES * vertices)
            .ok_or(TRUNCATED)?
            .to_vec();
        offset += SIDES * vertices;
        let stranded = bytes[stranded_offset + (segment >> 3)] & (1 << (segment & 7)) != 0;
        segments.push(StreetSegment {
            lngs,
            lats,
            densities,
            offset_meters,
            stranded,
        });
    }
    Ok(segments)
}

/// The z12 chunks, as `(x, y)` column-major, under `tile` grown by `margin` pixels on each side;
/// with no margin, just the ones it sits in. A chunk can lie off the world's edge.
pub fn chunks_around(tile: TileId, margin: f64) -> Vec<(i64, i64)> {
    let tile_size = crate::TILE_SIZE as f64;
    let chunk_px = tile_size * 2_f64.powi(tile.z as i32 - STREET_CHUNK_ZOOM as i32);
    let first = |index: u32| ((f64::from(index) * tile_size - margin) / chunk_px).floor() as i64;
    let last =
        |index: u32| ((f64::from(index + 1) * tile_size + margin) / chunk_px).ceil() as i64 - 1;
    let mut found = Vec::new();
    for chunk_x in first(tile.x)..=last(tile.x) {
        for chunk_y in first(tile.y)..=last(tile.y) {
            found.push((chunk_x, chunk_y));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(count: u32, stranded_offset: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"STCK");
        bytes.extend_from_slice(&4_u16.to_le_bytes());
        bytes.extend_from_slice(&(HEADER_BYTES as u16).to_le_bytes());
        bytes.extend_from_slice(&count.to_le_bytes());
        bytes.extend_from_slice(&stranded_offset.to_le_bytes());
        bytes.extend_from_slice(&(-74.0_f64).to_le_bytes());
        bytes.extend_from_slice(&40.5_f64.to_le_bytes());
        bytes.extend_from_slice(&1e-6_f64.to_le_bytes());
        bytes
    }

    // Two segments: a two-vertex sidewalk 3.2 m off its street, then a stranded one-vertex path.
    fn synthetic() -> Vec<u8> {
        let mut bytes = header(2, 0);
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.push(32);
        // +5, -3, then +200 (two bytes), 0
        bytes.extend_from_slice(&[10, 5, 0x90, 0x03, 0]);
        bytes.extend_from_slice(&[1, 2, 3, 4]);
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.push(0);
        bytes.extend_from_slice(&[1, 2]);
        bytes.extend_from_slice(&[9, 9]);
        let stranded_offset = bytes.len() as u32;
        bytes[12..16].copy_from_slice(&stranded_offset.to_le_bytes());
        bytes.push(0b10);
        bytes
    }

    #[test]
    fn a_synthetic_chunk_decodes() {
        let segments = decode_street_chunk(&synthetic()).expect("a chunk");
        assert_eq!(segments.len(), 2);
        let first = &segments[0];
        assert_eq!(first.lngs, vec![-74.0 + 5.0 * 1e-6, -74.0 + 205.0 * 1e-6]);
        assert_eq!(first.lats, vec![40.5 - 3.0 * 1e-6, 40.5 - 3.0 * 1e-6]);
        assert_eq!(first.densities, vec![1, 2, 3, 4]);
        assert_eq!(first.offset_meters, 32.0 * 0.1);
        assert!(!first.stranded);
        let second = &segments[1];
        assert_eq!(second.lngs, vec![-74.0 - 1e-6]);
        assert_eq!(second.lats, vec![40.5 + 1e-6]);
        assert_eq!(second.offset_meters, 0.0);
        assert!(second.stranded);
    }

    #[test]
    fn bad_bytes_are_refused() {
        assert_eq!(
            decode_street_chunk(b"STCX\x04\x00"),
            Err(DecodeError::BadMagic { expected: "STCK" })
        );
        let mut old = synthetic();
        old[4] = 3;
        assert!(matches!(
            decode_street_chunk(&old),
            Err(DecodeError::UnsupportedVersion { found: 3, .. })
        ));
        let whole = synthetic();
        // Cut inside the second segment's densities, and the header's stranded bits gone too.
        for cut in [10, HEADER_BYTES + 5, whole.len() - 2] {
            assert_eq!(
                decode_street_chunk(&whole[..cut]),
                Err(TRUNCATED),
                "cut at {cut}"
            );
        }
        let mut runaway = header(1, 0);
        runaway.extend_from_slice(&1_u16.to_le_bytes());
        runaway.push(0);
        runaway.extend_from_slice(&[0xff; 6]);
        let stranded_offset = runaway.len() as u32;
        runaway[12..16].copy_from_slice(&stranded_offset.to_le_bytes());
        runaway.push(0);
        assert!(matches!(
            decode_street_chunk(&runaway),
            Err(DecodeError::Invalid(_))
        ));
    }

    // Expected lists from the web's chunksAround.
    #[test]
    fn chunks_around_matches_the_web() {
        let tile = |z, x, y| TileId { z, x, y };
        assert_eq!(chunks_around(tile(12, 1204, 1540), 0.0), vec![(1204, 1540)]);
        let mut grown = Vec::new();
        for x in 1203..=1205 {
            for y in 1539..=1541 {
                grown.push((x, y));
            }
        }
        assert_eq!(chunks_around(tile(12, 1204, 1540), 3.0), grown);
        assert_eq!(chunks_around(tile(14, 4817, 6161), 0.0), vec![(1204, 1540)]);
        assert_eq!(
            chunks_around(tile(14, 4816, 6160), 9.5),
            vec![(1203, 1539), (1203, 1540), (1204, 1539), (1204, 1540)]
        );
        let mut coarse = Vec::new();
        for x in 1204..=1207 {
            for y in 1540..=1543 {
                coarse.push((x, y));
            }
        }
        assert_eq!(chunks_around(tile(10, 301, 385), 0.0), coarse);
        assert_eq!(chunks_around(tile(10, 301, 385), 2.0).len(), 36);
        assert_eq!(
            chunks_around(tile(16, 0, 0), 4.0),
            vec![(-1, -1), (-1, 0), (0, -1), (0, 0)]
        );
    }
}
