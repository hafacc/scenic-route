//! Vector tiles made on the device: a Mapbox Vector Tile v2 encoder for points and lines.
//!
//! A port of `web/src/tiles/vector-tile.ts`, which hands its features to vt-pbf's
//! `fromGeojsonVt`; this writes the same bytes: layers and tags in the order given, keys and
//! values each kept once per layer, numbers as vt-pbf types them.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use crate::TileId;

/// Units across one device-made tile: a level-12 tile redrawn at tile zoom 20 keeps a pixel of
/// precision.
pub const VECTOR_EXTENT: u32 = 65_536;

const TILE_PIXELS: f64 = 256.0;
const EARTH_RADIUS: f64 = 6_378_137.0;
const MAX_LATITUDE: f64 = 85.051_128_779_8;
const TRANSFORM_SCALE: f64 = 0.5 / (std::f64::consts::PI * EARTH_RADIUS);
const RADIANS_PER_DEGREE: f64 = std::f64::consts::PI / 180.0;

/// A feature property's value, which style expressions read with `["get", name]`.
#[derive(Clone, Debug, PartialEq)]
pub enum TagValue {
    /// A string.
    String(String),
    /// A number: a whole one is stored as an integer, any other as a double.
    Number(f64),
    /// A boolean.
    Bool(bool),
}

/// A feature's properties in the order they are written. The web writes an object's keys in
/// insertion order except that keys spelling an array index come first, ascending; callers
/// porting such an object list them that way.
pub type TileTags = Vec<(String, TagValue)>;

/// One point or line in tile units (0 to [`VECTOR_EXTENT`] across the tile, y running south).
#[derive(Clone, Debug, PartialEq)]
pub enum TileFeature {
    /// A single point.
    Point {
        /// Where it lies.
        point: [i32; 2],
        /// Its properties.
        tags: TileTags,
    },
    /// A line string.
    Line {
        /// Its vertices in order.
        line: Vec<[i32; 2]>,
        /// Its properties.
        tags: TileTags,
    },
}

/// The x of a longitude in 256-pixel tile pixels at `zoom`, as MapLibre and the tiler project it.
pub fn project_x(lng: f64, zoom: u32) -> f64 {
    let mercator_x = EARTH_RADIUS * lng * RADIANS_PER_DEGREE;
    TILE_PIXELS * zoom_scale(zoom) * (TRANSFORM_SCALE * mercator_x + 0.5)
}

/// The y of a latitude in 256-pixel tile pixels at `zoom`, running south.
pub fn project_y(lat: f64, zoom: u32) -> f64 {
    let clamped = lat.clamp(-MAX_LATITUDE, MAX_LATITUDE);
    let sin = libm::sin(clamped * RADIANS_PER_DEGREE);
    let mercator_y = EARTH_RADIUS * libm::log((1.0 + sin) / (1.0 - sin)) / 2.0;
    TILE_PIXELS * zoom_scale(zoom) * (-TRANSFORM_SCALE * mercator_y + 0.5)
}

fn zoom_scale(zoom: u32) -> f64 {
    2_f64.powi(zoom as i32)
}

// JavaScript's Math.round: halves round up, toward positive infinity.
fn round_half_up(value: f64) -> f64 {
    let floor = value.floor();
    if value - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

/// Where a longitude and latitude fall in a tile's units, rounded as the encoding stores them.
pub fn tile_units(tile: TileId, lng: f64, lat: f64) -> [i32; 2] {
    let scale = f64::from(VECTOR_EXTENT) / TILE_PIXELS;
    [
        round_half_up((project_x(lng, tile.z) - f64::from(tile.x) * TILE_PIXELS) * scale) as i32,
        round_half_up((project_y(lat, tile.z) - f64::from(tile.y) * TILE_PIXELS) * scale) as i32,
    ]
}

const VARINT: u32 = 0;
const FIXED64: u32 = 1;
const LENGTH_DELIMITED: u32 = 2;

fn write_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push((value as u8 & 0x7f) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn write_tag(out: &mut Vec<u8>, field: u32, wire_type: u32) {
    write_varint(out, u64::from(field << 3 | wire_type));
}

fn write_varint_field(out: &mut Vec<u8>, field: u32, value: u64) {
    write_tag(out, field, VARINT);
    write_varint(out, value);
}

fn write_bytes_field(out: &mut Vec<u8>, field: u32, bytes: &[u8]) {
    write_tag(out, field, LENGTH_DELIMITED);
    write_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

// A value's identity within a layer, as vt-pbf keys it by `typeof value + ":" + value`.
#[derive(Clone, PartialEq, Eq, Hash)]
enum ValueKey {
    String(String),
    Number(u64),
    Bool(bool),
}

fn value_key(value: &TagValue) -> ValueKey {
    match value {
        TagValue::String(text) => ValueKey::String(text.clone()),
        // -0 prints as 0 and every NaN as NaN, so each pair shares a key.
        TagValue::Number(number) if *number == 0.0 => ValueKey::Number(0_f64.to_bits()),
        TagValue::Number(number) if number.is_nan() => ValueKey::Number(f64::NAN.to_bits()),
        TagValue::Number(number) => ValueKey::Number(number.to_bits()),
        TagValue::Bool(flag) => ValueKey::Bool(*flag),
    }
}

fn write_value(value: &TagValue) -> Vec<u8> {
    let mut out = Vec::new();
    match value {
        TagValue::String(text) => write_bytes_field(&mut out, 1, text.as_bytes()),
        TagValue::Bool(flag) => write_varint_field(&mut out, 7, u64::from(*flag)),
        TagValue::Number(number) if number.fract() != 0.0 || !number.is_finite() => {
            write_tag(&mut out, 3, FIXED64);
            out.extend_from_slice(&number.to_le_bytes());
        }
        TagValue::Number(number) if *number < 0.0 => {
            write_varint_field(&mut out, 6, (-number * 2.0 - 1.0) as u64);
        }
        TagValue::Number(number) => write_varint_field(&mut out, 5, *number as u64),
    }
    out
}

fn command(id: u32, count: usize) -> u64 {
    ((count as u64) << 3) + u64::from(id & 7)
}

fn zigzag(value: i32) -> u64 {
    u64::from(((value << 1) ^ (value >> 31)) as u32)
}

// Appends the geometry's commands to `out`.
fn write_geometry(out: &mut Vec<u8>, points: &[[i32; 2]], is_point: bool) {
    write_varint(out, command(1, if is_point { points.len() } else { 1 }));
    let (mut x, mut y) = (0_i32, 0_i32);
    for (index, &[point_x, point_y]) in points.iter().enumerate() {
        if index == 1 && !is_point {
            write_varint(out, command(2, points.len() - 1));
        }
        write_varint(out, zigzag(point_x.wrapping_sub(x)));
        write_varint(out, zigzag(point_y.wrapping_sub(y)));
        (x, y) = (point_x, point_y);
    }
}

fn varint_length(value: u64) -> usize {
    (64 - (value | 1).leading_zeros() as usize).div_ceil(7)
}

// A multiply-and-rotate hash: a tile looks up a value per tag, where SipHash's resistance to
// chosen keys buys nothing.
#[derive(Default)]
struct MixHasher(u64);

impl Hasher for MixHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u64(u64::from(byte));
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

#[derive(Default)]
struct LayerKeys {
    keys: Vec<String>,
    values: Vec<TagValue>,
    value_index: HashMap<ValueKey, u64, BuildHasherDefault<MixHasher>>,
}

impl LayerKeys {
    // Appends the tags' key and value indices to `out`.
    fn properties(&mut self, tags: &TileTags, out: &mut Vec<u8>) {
        for (key, value) in tags {
            // A layer has a handful of keys, so a scan beats hashing each one.
            let key_index = match self.keys.iter().position(|kept| kept == key) {
                Some(index) => index as u64,
                None => {
                    self.keys.push(key.clone());
                    self.keys.len() as u64 - 1
                }
            };
            write_varint(out, key_index);
            let identity = value_key(value);
            let value_index = match self.value_index.get(&identity) {
                Some(&index) => index,
                None => {
                    self.values.push(value.clone());
                    let index = self.values.len() as u64 - 1;
                    self.value_index.insert(identity, index);
                    index
                }
            };
            write_varint(out, value_index);
        }
    }
}

fn write_layer(name: &str, features: &[TileFeature]) -> Vec<u8> {
    // Most of a feature is its geometry, at most ten bytes a point.
    let points: usize = features
        .iter()
        .map(|feature| match feature {
            TileFeature::Point { .. } => 1,
            TileFeature::Line { line, .. } => line.len(),
        })
        .sum();
    let mut out = Vec::with_capacity(points * 4 + features.len() * 8);
    write_varint_field(&mut out, 15, 2);
    write_bytes_field(&mut out, 1, name.as_bytes());
    write_varint_field(&mut out, 5, u64::from(VECTOR_EXTENT));
    let mut keys = LayerKeys::default();
    let (mut properties, mut geometry) = (Vec::new(), Vec::new());
    for feature in features {
        let (points, tags, kind): (&[[i32; 2]], &TileTags, u64) = match feature {
            TileFeature::Point { point, tags } => (std::slice::from_ref(point), tags, 1),
            TileFeature::Line { line, tags } => (line, tags, 2),
        };
        properties.clear();
        keys.properties(tags, &mut properties);
        geometry.clear();
        write_geometry(&mut geometry, points, kind == 1);
        // Each field's tag is one byte: fields 2, 3 and 4.
        let length = 1
            + varint_length(properties.len() as u64)
            + properties.len()
            + 1
            + varint_length(kind)
            + 1
            + varint_length(geometry.len() as u64)
            + geometry.len();
        write_tag(&mut out, 2, LENGTH_DELIMITED);
        write_varint(&mut out, length as u64);
        write_bytes_field(&mut out, 2, &properties);
        write_varint_field(&mut out, 3, kind);
        write_bytes_field(&mut out, 4, &geometry);
    }
    for key in &keys.keys {
        write_bytes_field(&mut out, 3, key.as_bytes());
    }
    for value in &keys.values {
        write_bytes_field(&mut out, 4, &write_value(value));
    }
    out
}

/// Encodes features, as `(source-layer name, features)` in order, as one vector tile.
pub fn encode_vector_tile(layers: &[(&str, &[TileFeature])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, features) in layers {
        write_bytes_field(&mut out, 3, &write_layer(name, features));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // A test-only protobuf reader, enough to read back what the encoder writes.
    struct Reader<'bytes> {
        bytes: &'bytes [u8],
        offset: usize,
    }

    impl<'bytes> Reader<'bytes> {
        fn new(bytes: &'bytes [u8]) -> Self {
            Self { bytes, offset: 0 }
        }

        fn done(&self) -> bool {
            self.offset >= self.bytes.len()
        }

        fn varint(&mut self) -> u64 {
            let mut value = 0;
            let mut shift = 0;
            loop {
                let byte = self.bytes[self.offset];
                self.offset += 1;
                value |= u64::from(byte & 0x7f) << shift;
                shift += 7;
                if byte & 0x80 == 0 {
                    return value;
                }
            }
        }

        fn field(&mut self) -> (u32, Field<'bytes>) {
            let tag = self.varint();
            let field = (tag >> 3) as u32;
            match (tag & 7) as u32 {
                VARINT => (field, Field::Varint(self.varint())),
                FIXED64 => {
                    let bytes: [u8; 8] = self.bytes[self.offset..self.offset + 8]
                        .try_into()
                        .expect("eight bytes");
                    self.offset += 8;
                    (field, Field::Double(f64::from_le_bytes(bytes)))
                }
                LENGTH_DELIMITED => {
                    let length = self.varint() as usize;
                    let bytes = &self.bytes[self.offset..self.offset + length];
                    self.offset += length;
                    (field, Field::Bytes(bytes))
                }
                other => panic!("wire type {other}"),
            }
        }

        fn packed(bytes: &[u8]) -> Vec<u64> {
            let mut reader = Reader::new(bytes);
            let mut values = Vec::new();
            while !reader.done() {
                values.push(reader.varint());
            }
            values
        }
    }

    enum Field<'bytes> {
        Varint(u64),
        Double(f64),
        Bytes(&'bytes [u8]),
    }

    fn bytes(field: Field<'_>) -> &[u8] {
        match field {
            Field::Bytes(bytes) => bytes,
            _ => panic!("not length-delimited"),
        }
    }

    fn unzigzag(value: u64) -> i32 {
        ((value >> 1) as i32) ^ -((value & 1) as i32)
    }

    #[derive(Debug, PartialEq)]
    struct DecodedLayer {
        name: String,
        version: u64,
        extent: u64,
        features: Vec<TileFeature>,
    }

    fn decode_value(bytes: &[u8]) -> TagValue {
        let (field, value) = Reader::new(bytes).field();
        match (field, value) {
            (1, Field::Bytes(text)) => {
                TagValue::String(String::from_utf8(text.to_vec()).expect("UTF-8"))
            }
            (3, Field::Double(number)) => TagValue::Number(number),
            (5, Field::Varint(number)) => TagValue::Number(number as f64),
            (6, Field::Varint(number)) => TagValue::Number(f64::from(unzigzag(number))),
            (7, Field::Varint(flag)) => TagValue::Bool(flag != 0),
            _ => panic!("value field {field}"),
        }
    }

    fn decode_geometry(commands: &[u64], kind: u64) -> Vec<[i32; 2]> {
        let mut points = Vec::new();
        let (mut x, mut y) = (0, 0);
        let mut index = 0;
        while index < commands.len() {
            let (id, count) = (commands[index] & 7, commands[index] >> 3);
            index += 1;
            assert!(id == 1 || id == 2, "command {id}");
            for _ in 0..count {
                x += unzigzag(commands[index]);
                y += unzigzag(commands[index + 1]);
                index += 2;
                points.push([x, y]);
            }
        }
        assert!(kind == 1 || kind == 2);
        points
    }

    fn decode(tile: &[u8]) -> Vec<DecodedLayer> {
        let mut layers = Vec::new();
        let mut reader = Reader::new(tile);
        while !reader.done() {
            let (field, layer) = reader.field();
            assert_eq!(field, 3);
            let mut layer_reader = Reader::new(bytes(layer));
            let mut decoded = DecodedLayer {
                name: String::new(),
                version: 1,
                extent: 4096,
                features: Vec::new(),
            };
            let mut raw_features = Vec::new();
            let mut keys = Vec::new();
            let mut values = Vec::new();
            while !layer_reader.done() {
                match layer_reader.field() {
                    (15, Field::Varint(version)) => decoded.version = version,
                    (1, Field::Bytes(name)) => {
                        decoded.name = String::from_utf8(name.to_vec()).expect("UTF-8")
                    }
                    (5, Field::Varint(extent)) => decoded.extent = extent,
                    (2, Field::Bytes(feature)) => raw_features.push(feature),
                    (3, Field::Bytes(key)) => {
                        keys.push(String::from_utf8(key.to_vec()).expect("UTF-8"))
                    }
                    (4, Field::Bytes(value)) => values.push(decode_value(value)),
                    (other, _) => panic!("layer field {other}"),
                }
            }
            for feature in raw_features {
                let mut feature_reader = Reader::new(feature);
                let (mut tags, mut kind, mut geometry) = (Vec::new(), 0, Vec::new());
                while !feature_reader.done() {
                    match feature_reader.field() {
                        (2, Field::Bytes(packed)) => tags = Reader::packed(packed),
                        (3, Field::Varint(value)) => kind = value,
                        (4, Field::Bytes(packed)) => geometry = Reader::packed(packed),
                        (other, _) => panic!("feature field {other}"),
                    }
                }
                let tags: TileTags = tags
                    .chunks(2)
                    .map(|pair| {
                        (
                            keys[pair[0] as usize].clone(),
                            values[pair[1] as usize].clone(),
                        )
                    })
                    .collect();
                let points = decode_geometry(&geometry, kind);
                decoded.features.push(if kind == 1 {
                    TileFeature::Point {
                        point: points[0],
                        tags,
                    }
                } else {
                    TileFeature::Line { line: points, tags }
                });
            }
            layers.push(decoded);
        }
        layers
    }

    fn tag(key: &str, value: TagValue) -> (String, TagValue) {
        (key.to_owned(), value)
    }

    // The features ./vector-tile.ts encodes in the web's check (see web_bytes).
    fn sample() -> (Vec<TileFeature>, Vec<TileFeature>) {
        let streets = vec![
            TileFeature::Line {
                line: vec![[10, 20], [300, -5], [65_536, 40_000]],
                tags: vec![
                    tag("level", TagValue::Number(3.0)),
                    tag("name", TagValue::String("Elm St".to_owned())),
                    tag("lit", TagValue::Bool(true)),
                ],
            },
            TileFeature::Line {
                line: vec![[0, 0], [-100, 70_000]],
                tags: vec![
                    tag("level", TagValue::Number(-2.0)),
                    tag("share", TagValue::Number(0.25)),
                    tag("lit", TagValue::Bool(true)),
                ],
            },
        ];
        let dots = vec![
            TileFeature::Point {
                point: [32_768, 1],
                tags: vec![
                    tag("genus", TagValue::String("3".to_owned())),
                    tag("level", TagValue::Number(3.0)),
                ],
            },
            TileFeature::Point {
                point: [5, 5],
                tags: Vec::new(),
            },
        ];
        (streets, dots)
    }

    #[test]
    fn a_tile_reads_back() {
        let (streets, dots) = sample();
        let tile = encode_vector_tile(&[("streets", &streets), ("dots", &dots)]);
        let layers = decode(&tile);
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[0].name, "streets");
        assert_eq!(layers[0].version, 2);
        assert_eq!(layers[0].extent, 65_536);
        assert_eq!(layers[0].features, streets);
        assert_eq!(layers[1].name, "dots");
        assert_eq!(layers[1].features, dots);
    }

    #[test]
    fn keys_and_values_are_kept_once_per_layer() {
        let (streets, _) = sample();
        let tile = encode_vector_tile(&[("streets", &streets)]);
        let mut reader = Reader::new(bytes(Reader::new(&tile).field().1));
        let (mut keys, mut values) = (0, 0);
        while !reader.done() {
            match reader.field().0 {
                3 => keys += 1,
                4 => values += 1,
                _ => {}
            }
        }
        // level, name, lit, share; 3, "Elm St", true, -2, 0.25
        assert_eq!((keys, values), (4, 5));
    }

    // From web/: bun -e 'import { encodeVectorTile } from "./src/tiles/vector-tile";
    // console.log([...encodeVectorTile({ streets: [
    //   { type: "line", line: [[10, 20], [300, -5], [65536, 40000]], tags: { level: 3, name: "Elm St", lit: true } },
    //   { type: "line", line: [[0, 0], [-100, 70000]], tags: { level: -2, share: 0.25, lit: true } }],
    // dots: [{ type: "point", point: [32768, 1], tags: { genus: "3", level: 3 } },
    //   { type: "point", point: [5, 5], tags: {} }] })].join(","))'
    const WEB_BYTES: &[u8] = &[
        26, 123, 120, 2, 10, 7, 115, 116, 114, 101, 101, 116, 115, 40, 128, 128, 4, 18, 25, 18, 6,
        0, 0, 1, 1, 2, 2, 24, 2, 34, 13, 9, 20, 40, 18, 196, 4, 49, 168, 251, 7, 138, 241, 4, 18,
        21, 18, 6, 0, 3, 3, 4, 2, 2, 24, 2, 34, 9, 9, 0, 0, 10, 199, 1, 224, 197, 8, 26, 5, 108,
        101, 118, 101, 108, 26, 4, 110, 97, 109, 101, 26, 3, 108, 105, 116, 26, 5, 115, 104, 97,
        114, 101, 34, 2, 40, 3, 34, 8, 10, 6, 69, 108, 109, 32, 83, 116, 34, 2, 56, 1, 34, 2, 48,
        3, 34, 9, 25, 0, 0, 0, 0, 0, 0, 208, 63, 26, 63, 120, 2, 10, 4, 100, 111, 116, 115, 40,
        128, 128, 4, 18, 15, 18, 4, 0, 0, 1, 1, 24, 1, 34, 5, 9, 128, 128, 4, 2, 18, 9, 18, 0, 24,
        1, 34, 3, 9, 10, 10, 26, 5, 103, 101, 110, 117, 115, 26, 5, 108, 101, 118, 101, 108, 34, 3,
        10, 1, 51, 34, 2, 40, 3,
    ];

    #[test]
    fn the_web_writes_the_same_bytes() {
        let (streets, dots) = sample();
        assert_eq!(
            encode_vector_tile(&[("streets", &streets), ("dots", &dots)]),
            WEB_BYTES
        );
    }

    // From web/: tileUnits from ./src/tiles/vector-tile at the same tiles and places.
    #[test]
    fn tile_units_match_the_web() {
        let tile = TileId {
            z: 14,
            x: 4823,
            y: 6160,
        };
        assert_eq!(tile_units(tile, -74.0, 40.7), [77_187, 54_910]);
        let tile = TileId {
            z: 14,
            x: 4823,
            y: 6159,
        };
        assert_eq!(tile_units(tile, -74.012_345_6, 40.7222), [40_365, 33_093]);
    }
}
