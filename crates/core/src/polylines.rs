//! The polyline and name layouts the overlay blobs share: a port of `readPolyline` and
//! `decodeNames` in `web/src/tiles/polylines.ts`, bounds-checked.

use crate::bytes::Reader;
use crate::error::DecodeError;

/// One polyline's vertices.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Polyline {
    pub lngs: Vec<f64>,
    pub lats: Vec<f64>,
}

/// A blob's coordinate grid: vertex `q` sits at `origin + q * scale`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Grid {
    pub origin_lng: f64,
    pub origin_lat: f64,
    pub scale: f64,
}

impl Grid {
    /// The grid every overlay blob keeps at bytes 16, 24 and 32 of its header.
    pub fn read(reader: &Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            origin_lng: reader.f64(16)?,
            origin_lat: reader.f64(24)?,
            scale: reader.f64(32)?,
        })
    }
}

// The tiler's zigzag, on the web's doubles rather than 32-bit integers.
fn unzigzag(value: u64) -> i64 {
    if value.is_multiple_of(2) {
        (value / 2) as i64
    } else {
        -(((value - 1) / 2) as i64) - 1
    }
}

/// A signed zigzag varint.
pub(crate) fn read_varint(reader: &Reader<'_>, cursor: &mut usize) -> Result<i64, DecodeError> {
    reader.unsigned_varint(cursor).map(unzigzag)
}

/// `vertices` varint (lng, lat) deltas, the first from the grid's origin, the rest from the
/// previous vertex.
pub(crate) fn read_polyline(
    reader: &Reader<'_>,
    cursor: &mut usize,
    vertices: usize,
    grid: Grid,
) -> Result<Polyline, DecodeError> {
    // Each vertex takes at least two bytes, so a corrupt count can't allocate past the blob.
    let capacity = vertices.min(reader.bytes.len() / 2);
    let mut polyline = Polyline {
        lngs: Vec::with_capacity(capacity),
        lats: Vec::with_capacity(capacity),
    };
    let mut quantized_x: i64 = 0;
    let mut quantized_y: i64 = 0;
    for _ in 0..vertices {
        quantized_x = quantized_x.wrapping_add(read_varint(reader, cursor)?);
        quantized_y = quantized_y.wrapping_add(read_varint(reader, cursor)?);
        polyline
            .lngs
            .push(grid.origin_lng + quantized_x as f64 * grid.scale);
        polyline
            .lats
            .push(grid.origin_lat + quantized_y as f64 * grid.scale);
    }
    Ok(polyline)
}

/// A u32 count, then each name as a u16 byte length and that many UTF-8 bytes.
pub(crate) fn read_names(reader: &Reader<'_>, at: usize) -> Result<Vec<String>, DecodeError> {
    let count = reader.usize(at)?;
    let mut names = Vec::with_capacity(count.min(reader.bytes.len() / 2));
    let mut cursor = at + 4;
    for _ in 0..count {
        let length = usize::from(reader.u16(cursor)?);
        cursor += 2;
        let text = String::from_utf8_lossy(reader.slice(cursor, length)?);
        // TextDecoder drops a leading byte order mark.
        names.push(text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned());
        cursor += length;
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_zigzag_deltas_from_the_origin() {
        // +2, -1, then -3, +1 (zigzag 4, 1, 5, 2)
        let bytes = [4_u8, 1, 5, 2];
        let reader = Reader::new(&bytes, "test");
        let grid = Grid {
            origin_lng: 10.0,
            origin_lat: 20.0,
            scale: 0.5,
        };
        let mut cursor = 0;
        let polyline = read_polyline(&reader, &mut cursor, 2, grid).expect("read");
        assert_eq!(polyline.lngs, [11.0, 9.5]);
        assert_eq!(polyline.lats, [19.5, 20.0]);
        assert!(read_polyline(&reader, &mut 0, 3, grid).is_err());
    }
}
