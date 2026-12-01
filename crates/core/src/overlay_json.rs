//! GeoJSON written as the web hands its overlays to MapLibre, and the JavaScript arithmetic the
//! overlays' ports need to place their vertices where the web does.

use std::fmt::Write as _;

/// One property value of a feature.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Property<'a> {
    /// A string.
    Text(&'a str),
    /// A number.
    Number(f64),
    /// A pair of numbers, written as an array.
    Pair([f64; 2]),
}

/// A FeatureCollection written feature by feature, numbers as `JSON.stringify` reads back.
pub(crate) struct FeatureCollection {
    out: String,
    features: usize,
}

impl FeatureCollection {
    pub(crate) fn new() -> Self {
        Self {
            out: String::from(r#"{"type":"FeatureCollection","features":["#),
            features: 0,
        }
    }

    /// Adds a Point feature.
    pub(crate) fn point(&mut self, lng: f64, lat: f64, properties: &[(&str, Property<'_>)]) {
        self.open("Point");
        self.position(lng, lat);
        self.close(properties);
    }

    /// Adds a LineString feature.
    pub(crate) fn line(
        &mut self,
        coordinates: impl IntoIterator<Item = [f64; 2]>,
        properties: &[(&str, Property<'_>)],
    ) {
        self.open("LineString");
        self.ring(coordinates);
        self.close(properties);
    }

    /// Adds a Polygon feature.
    pub(crate) fn polygon(&mut self, rings: &[Vec<[f64; 2]>], properties: &[(&str, Property<'_>)]) {
        self.open("Polygon");
        self.rings(rings);
        self.close(properties);
    }

    /// Adds a MultiPolygon feature.
    pub(crate) fn multi_polygon(
        &mut self,
        polygons: &[Vec<Vec<[f64; 2]>>],
        properties: &[(&str, Property<'_>)],
    ) {
        self.open("MultiPolygon");
        self.out.push('[');
        for (index, rings) in polygons.iter().enumerate() {
            if index > 0 {
                self.out.push(',');
            }
            self.rings(rings);
        }
        self.out.push(']');
        self.close(properties);
    }

    /// The collection's bytes.
    pub(crate) fn finish(mut self) -> Vec<u8> {
        self.out.push_str("]}");
        self.out.into_bytes()
    }

    fn open(&mut self, kind: &str) {
        if self.features > 0 {
            self.out.push(',');
        }
        self.features += 1;
        let _ = write!(
            self.out,
            r#"{{"type":"Feature","geometry":{{"type":"{kind}","coordinates":"#
        );
    }

    fn close(&mut self, properties: &[(&str, Property<'_>)]) {
        self.out.push_str(r#"},"properties":{"#);
        for (index, (key, value)) in properties.iter().enumerate() {
            if index > 0 {
                self.out.push(',');
            }
            self.string(key);
            self.out.push(':');
            match *value {
                Property::Text(text) => self.string(text),
                Property::Number(number) => self.number(number),
                Property::Pair([first, second]) => {
                    self.out.push('[');
                    self.number(first);
                    self.out.push(',');
                    self.number(second);
                    self.out.push(']');
                }
            }
        }
        self.out.push_str("}}");
    }

    fn rings(&mut self, rings: &[Vec<[f64; 2]>]) {
        self.out.push('[');
        for (index, ring) in rings.iter().enumerate() {
            if index > 0 {
                self.out.push(',');
            }
            self.ring(ring.iter().copied());
        }
        self.out.push(']');
    }

    fn ring(&mut self, coordinates: impl IntoIterator<Item = [f64; 2]>) {
        self.out.push('[');
        for (index, [lng, lat]) in coordinates.into_iter().enumerate() {
            if index > 0 {
                self.out.push(',');
            }
            self.position(lng, lat);
        }
        self.out.push(']');
    }

    fn position(&mut self, lng: f64, lat: f64) {
        self.out.push('[');
        self.number(lng);
        self.out.push(',');
        self.number(lat);
        self.out.push(']');
    }

    // JSON.stringify writes -0 as 0 and a value that is not finite as null.
    fn number(&mut self, value: f64) {
        if !value.is_finite() {
            self.out.push_str("null");
        } else if value == 0.0 {
            self.out.push('0');
        } else {
            let _ = write!(self.out, "{value}");
        }
    }

    fn string(&mut self, text: &str) {
        self.out
            .push_str(&serde_json::to_string(text).unwrap_or_else(|_| String::from("\"\"")));
    }
}

/// `Math.hypot` of two numbers, as [`js_hypot_of`].
pub(crate) fn js_hypot(first: f64, second: f64) -> f64 {
    js_hypot_of(&[first, second])
}

/// `Math.hypot` as JavaScript engines compute it: scaled by the largest, the squares summed with
/// Kahan's compensation. The last bit decides how many steps a line is cut into.
pub(crate) fn js_hypot_of(values: &[f64]) -> f64 {
    let mut largest: f64 = 0.0;
    for value in values {
        if value.is_nan() {
            return if values.iter().any(|value| value.is_infinite()) {
                f64::INFINITY
            } else {
                f64::NAN
            };
        }
        largest = largest.max(value.abs());
    }
    if largest == f64::INFINITY {
        f64::INFINITY
    } else if largest == 0.0 {
        0.0
    } else {
        let mut sum = 0.0;
        let mut compensation = 0.0;
        for value in values {
            let scaled = value.abs() / largest;
            let summand = scaled * scaled - compensation;
            let preliminary = sum + summand;
            compensation = (preliminary - sum) - summand;
            sum = preliminary;
        }
        sum.sqrt() * largest
    }
}

// Long names truncate with an ellipsis so a name stays one bounded line; web/src/map/names.ts.
const NAME_MAX_CHARS: usize = 26;

/// A name as the map draws it: cut with an ellipsis past 26 UTF-16 units, as `shownName`.
pub(crate) fn shown_name(name: &str) -> String {
    let units: Vec<u16> = name.encode_utf16().collect();
    if units.len() > NAME_MAX_CHARS {
        let mut shown = String::from_utf16_lossy(&units[..NAME_MAX_CHARS - 1]);
        shown.push('…');
        shown
    } else {
        name.to_owned()
    }
}

const EARTH_RADIUS: f64 = 6_378_137.0;
const TRANSFORM_SCALE: f64 = 0.5 / (std::f64::consts::PI * EARTH_RADIUS);

/// The longitude and latitude of 256-pixel tile pixels at `zoom`, as `unproject` in
/// `web/src/tiles/mercator.ts`.
pub(crate) fn unproject(x: f64, y: f64, zoom: u32) -> [f64; 2] {
    let scale = 256.0 * 2_f64.powi(zoom as i32);
    let mercator_x = (x / scale - 0.5) / TRANSFORM_SCALE;
    let mercator_y = (y / scale - 0.5) / -TRANSFORM_SCALE;
    [
        (mercator_x * (180.0 / std::f64::consts::PI)) / EARTH_RADIUS,
        (2.0 * (mercator_y / EARTH_RADIUS).exp().atan() - std::f64::consts::PI / 2.0)
            * (180.0 / std::f64::consts::PI),
    ]
}

/// Meters per degree of latitude, as the web's overlays measure it.
pub(crate) const METERS_PER_DEGREE_LAT: f64 = 111_320.0;

/// Meters per degree of longitude at `lat`.
pub(crate) fn meters_per_lng(lat: f64) -> f64 {
    METERS_PER_DEGREE_LAT * (lat * std::f64::consts::PI / 180.0).cos()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_numbers_as_json_stringify_does() {
        let mut collection = FeatureCollection::new();
        collection.point(
            -73.5,
            -0.0,
            &[
                ("name", Property::Text("A \"quoted\" name")),
                ("rank", Property::Number(3.0)),
                ("offset", Property::Pair([0.25, f64::NAN])),
            ],
        );
        let text = String::from_utf8(collection.finish()).expect("UTF-8");
        assert_eq!(
            text,
            r#"{"type":"FeatureCollection","features":[{"type":"Feature","geometry":{"type":"Point","coordinates":[-73.5,0]},"properties":{"name":"A \"quoted\" name","rank":3,"offset":[0.25,null]}}]}"#
        );
    }

    #[test]
    fn hypot_matches_the_engines() {
        assert_eq!(js_hypot(3.0, 4.0), 5.0);
        assert_eq!(js_hypot(0.0, -0.0), 0.0);
        assert_eq!(js_hypot_of(&[2.0, 3.0, 6.0]), 7.0);
    }

    #[test]
    fn long_names_are_cut_by_utf16_units() {
        assert_eq!(shown_name("short"), "short");
        let long = "abcdefghijklmnopqrstuvwxyz0";
        assert_eq!(shown_name(long), "abcdefghijklmnopqrstuvwxy…");
    }
}
