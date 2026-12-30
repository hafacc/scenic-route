//! Vector tiles held inside the range MapLibre GL JS clamps vertices to on load, which MapLibre
//! Native does not: past it Native's packed line vertices overflow and draw as straight lines
//! across the map. The core's encoder stays as the web's, byte for byte; only what the apps are
//! served is clamped.

// GL JS scales each layer to this extent and clamps vertices to -16384..=16383 there.
const GL_EXTENT: i64 = 8192;
const GL_LOW: i64 = -16384;
const GL_HIGH: i64 = 16383;

const DEFAULT_EXTENT: u64 = 4096;

/// The tile with every vertex of every layer clamped to GL JS's range in that layer's extent; every
/// other byte stays as it was.
pub(super) fn clamp_vector_tile(tile: &[u8]) -> Vec<u8> {
    rewrite(tile, 3, clamp_layer)
}

fn clamp_layer(layer: &[u8]) -> Vec<u8> {
    let mut extent = DEFAULT_EXTENT;
    for field in Fields::new(layer) {
        if let (5, Value::Varint(value)) = (field.number, &field.value) {
            extent = *value;
        }
    }
    let extent = i64::try_from(extent).unwrap_or(i64::MAX / GL_EXTENT);
    // The integer range of [GL_LOW, GL_HIGH] scaled by extent / GL_EXTENT.
    let low = (GL_LOW * extent).div_euclid(GL_EXTENT)
        + i64::from((GL_LOW * extent).rem_euclid(GL_EXTENT) != 0);
    let high = (GL_HIGH * extent).div_euclid(GL_EXTENT);
    rewrite(layer, 2, |feature| {
        rewrite(feature, 4, |geometry| clamp_geometry(geometry, low, high))
    })
}

// The message with each length-delimited field `number` replaced by `change` of its bytes.
fn rewrite(message: &[u8], number: u64, change: impl Fn(&[u8]) -> Vec<u8>) -> Vec<u8> {
    let mut out = Vec::with_capacity(message.len());
    for field in Fields::new(message) {
        match field.value {
            Value::Bytes(bytes) if field.number == number => {
                let changed = change(bytes);
                put_varint(&mut out, number << 3 | 2);
                put_varint(&mut out, changed.len() as u64);
                out.extend_from_slice(&changed);
            }
            _ => out.extend_from_slice(field.raw),
        }
    }
    out
}

// The packed geometry with each vertex clamped and its deltas taken again from the clamped ones.
fn clamp_geometry(packed: &[u8], low: i64, high: i64) -> Vec<u8> {
    let mut integers = Vec::new();
    let mut index = 0;
    while let Some(value) = read_varint(packed, &mut index) {
        integers.push(value);
    }
    let mut out = Vec::with_capacity(packed.len());
    let (mut x, mut y) = (0_i64, 0_i64);
    let (mut written_x, mut written_y) = (0_i64, 0_i64);
    let mut position = 0;
    while position < integers.len() {
        let command = integers[position];
        position += 1;
        put_varint(&mut out, command);
        if !matches!(command & 7, 1 | 2) {
            continue;
        }
        for _ in 0..command >> 3 {
            let (Some(&dx), Some(&dy)) = (integers.get(position), integers.get(position + 1))
            else {
                break;
            };
            position += 2;
            x += unzigzag(dx);
            y += unzigzag(dy);
            let (clamped_x, clamped_y) = (x.clamp(low, high), y.clamp(low, high));
            put_varint(&mut out, zigzag(clamped_x - written_x));
            put_varint(&mut out, zigzag(clamped_y - written_y));
            (written_x, written_y) = (clamped_x, clamped_y);
        }
    }
    out
}

fn unzigzag(value: u64) -> i64 {
    (value >> 1) as i64 ^ -((value & 1) as i64)
}

fn zigzag(value: i64) -> u64 {
    ((value << 1) ^ (value >> 63)) as u64
}

fn read_varint(bytes: &[u8], index: &mut usize) -> Option<u64> {
    let mut value = 0_u64;
    let mut shift = 0;
    while let Some(&byte) = bytes.get(*index) {
        *index += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Some(value);
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
    }
    None
}

fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push((value & 0x7f) as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

enum Value<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Fixed,
}

struct Field<'a> {
    number: u64,
    raw: &'a [u8],
    value: Value<'a>,
}

// A message's fields in order; reading stops at the first malformed one.
struct Fields<'a> {
    bytes: &'a [u8],
    index: usize,
}

impl<'a> Fields<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, index: 0 }
    }
}

impl<'a> Iterator for Fields<'a> {
    type Item = Field<'a>;

    fn next(&mut self) -> Option<Field<'a>> {
        let start = self.index;
        let key = read_varint(self.bytes, &mut self.index)?;
        let value = match key & 7 {
            0 => Value::Varint(read_varint(self.bytes, &mut self.index)?),
            1 | 5 => {
                self.index += if key & 7 == 1 { 8 } else { 4 };
                if self.index > self.bytes.len() {
                    return None;
                }
                Value::Fixed
            }
            2 => {
                let length = usize::try_from(read_varint(self.bytes, &mut self.index)?).ok()?;
                let end = self.index.checked_add(length)?;
                let bytes = self.bytes.get(self.index..end)?;
                self.index = end;
                Value::Bytes(bytes)
            }
            _ => return None,
        };
        Some(Field {
            number: key >> 3,
            raw: &self.bytes[start..self.index],
            value,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(number: u64, bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        put_varint(&mut out, number << 3 | 2);
        put_varint(&mut out, bytes.len() as u64);
        out.extend_from_slice(bytes);
        out
    }

    // A tile of one layer, extent 65536, holding one line through `points`.
    fn tile(points: &[(i64, i64)]) -> Vec<u8> {
        let mut geometry = Vec::new();
        put_varint(&mut geometry, 1 << 3 | 1);
        put_varint(&mut geometry, zigzag(points[0].0));
        put_varint(&mut geometry, zigzag(points[0].1));
        put_varint(&mut geometry, ((points.len() as u64 - 1) << 3) | 2);
        for pair in points.windows(2) {
            put_varint(&mut geometry, zigzag(pair[1].0 - pair[0].0));
            put_varint(&mut geometry, zigzag(pair[1].1 - pair[0].1));
        }
        let mut feature = vec![3 << 3, 2];
        feature.extend(message(4, &geometry));
        let mut layer = vec![15 << 3, 2];
        layer.extend(message(1, b"streets"));
        layer.extend(message(2, &feature));
        layer.push(5 << 3);
        put_varint(&mut layer, 65536);
        message(3, &layer)
    }

    #[test]
    fn vertices_past_the_range_gl_js_keeps_are_clamped_to_it() {
        assert_eq!(
            clamp_vector_tile(&tile(&[(-200_000, 5), (300_000, 7), (10, 20)])),
            tile(&[(-131_072, 5), (131_064, 7), (10, 20)])
        );
        let inside = tile(&[(10, 20), (65_000, 64_000), (-1_000, 70_000)]);
        assert_eq!(clamp_vector_tile(&inside), inside);
    }

    #[test]
    fn a_4096_extent_clamps_at_its_own_scale() {
        let mut layer = message(1, b"dots");
        layer.push(5 << 3);
        put_varint(&mut layer, 4096);
        let mut geometry = Vec::new();
        put_varint(&mut geometry, 1 << 3 | 1);
        put_varint(&mut geometry, zigzag(9_000));
        put_varint(&mut geometry, zigzag(-9_000));
        let mut feature = vec![3 << 3, 1];
        feature.extend(message(4, &geometry));
        layer.extend(message(2, &feature));
        let clamped = clamp_vector_tile(&message(3, &layer));
        let mut expected_geometry = Vec::new();
        put_varint(&mut expected_geometry, 1 << 3 | 1);
        put_varint(&mut expected_geometry, zigzag(8_191));
        put_varint(&mut expected_geometry, zigzag(-8_192));
        let mut expected_feature = vec![3 << 3, 1];
        expected_feature.extend(message(4, &expected_geometry));
        let mut expected_layer = message(1, b"dots");
        expected_layer.push(5 << 3);
        put_varint(&mut expected_layer, 4096);
        expected_layer.extend(message(2, &expected_feature));
        assert_eq!(clamped, message(3, &expected_layer));
    }
}
