//! Lens-mode share links: the lens half of the web's `src/url-state.ts` (`decodeLenses`,
//! `decodeView`, `decodeDestQuery`, `encodeLensShare`, `formatHash`), byte for byte.

use crate::lens::{Hills, Sun, default_lens, lens_by_id};
use crate::snap::LatLng;

/// The site a share link opens.
pub const SHARE_ORIGIN: &str = "https://scenic.hafa.cc/";

const COORD_DIGITS: usize = 6;
const ZOOM_DIGITS: usize = 2;
const MAX_ZOOM: f64 = 22.0;
// The keys that say more than where to look, and the view's.
const LINK_KEYS: [&str; 14] = [
    "from",
    "to",
    "pin",
    "q",
    "lens",
    "alt",
    "sun",
    "hills",
    "ferries",
    "at",
    "city",
    "pollen-off",
    "time",
    "date",
];

/// Where a link looks: the center and the tile zoom (MapLibre's is one less).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinkCamera {
    /// The center.
    pub center: LatLng,
    /// The tile zoom.
    pub tile_zoom: f64,
}

/// What a lens-mode link carries; each field None (or empty) where the link leaves it to the
/// reader's own settings.
#[derive(Clone, Debug, Default, PartialEq)]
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
    /// Whether ferries are allowed.
    pub ferries: Option<bool>,
    /// Where to look.
    pub camera: Option<LinkCamera>,
    /// The region id.
    pub region: Option<String>,
    /// The pollen trees switched off; None where the link does not say.
    pub pollen_off: Option<Vec<String>>,
    /// Shared text to look up (`q=`).
    pub query: Option<String>,
}

impl LinkState {
    /// Whether the link says anything at all.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

fn hex_value(byte: u8) -> Option<u8> {
    char::from(byte).to_digit(16).map(|digit| digit as u8)
}

// `application/x-www-form-urlencoded` parsing, as `URLSearchParams` does it.
fn form_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => out.push(b' '),
            b'%' if index + 2 < bytes.len()
                && hex_value(bytes[index + 1]).is_some()
                && hex_value(bytes[index + 2]).is_some() =>
            {
                let high = hex_value(bytes[index + 1]).unwrap_or_default();
                let low = hex_value(bytes[index + 2]).unwrap_or_default();
                out.push(high * 16 + low);
                index += 2;
            }
            byte => out.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `application/x-www-form-urlencoded` serializing, as `URLSearchParams.toString` does it.
pub(crate) fn form_encode(pairs: &[(&str, String)]) -> String {
    let encode = |text: &str| {
        let mut out = String::new();
        for byte in text.bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                    out.push(char::from(byte));
                }
                b' ' => out.push('+'),
                _ => out.push_str(&format!("%{byte:02X}")),
            }
        }
        out
    };
    pairs
        .iter()
        .map(|(key, value)| format!("{}={}", encode(key), encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// A hash's parameters, in order.
struct Params(Vec<(String, String)>);

impl Params {
    fn parse(hash: &str) -> Self {
        let text = hash.strip_prefix('#').unwrap_or(hash);
        Self(
            text.split('&')
                .filter(|pair| !pair.is_empty())
                .map(|pair| match pair.split_once('=') {
                    Some((key, value)) => (form_decode(key), form_decode(value)),
                    None => (form_decode(pair), String::new()),
                })
                .collect(),
        )
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }
}

// JavaScript's whitespace, which `trim` strips: Rust's lacks U+FEFF and adds U+0085.
fn is_js_space(character: char) -> bool {
    character == '\u{feff}' || (character.is_whitespace() && character != '\u{85}')
}

// JavaScript's `Number(text)`, NaN for a blank.
fn read_number(text: Option<&str>) -> f64 {
    let Some(text) = text else {
        return f64::NAN;
    };
    let trimmed = text.trim_matches(is_js_space);
    if trimmed.is_empty() {
        return f64::NAN;
    }
    let (sign, unsigned) = match trimmed.as_bytes()[0] {
        b'-' => (-1.0, &trimmed[1..]),
        b'+' => (1.0, &trimmed[1..]),
        _ => (1.0, trimmed),
    };
    if unsigned.starts_with(['+', '-']) {
        return f64::NAN;
    }
    if unsigned == "Infinity" {
        return sign * f64::INFINITY;
    }
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(digits) = trimmed.strip_prefix(prefix) {
            let value = digits.chars().try_fold(0.0, |value, digit| {
                digit
                    .to_digit(radix)
                    .map(|digit| value * f64::from(radix) + f64::from(digit))
            });
            return value.filter(|_| !digits.is_empty()).unwrap_or(f64::NAN);
        }
    }
    let decimal = unsigned
        .bytes()
        .all(|byte| byte.is_ascii_digit() || matches!(byte, b'.' | b'e' | b'E' | b'+' | b'-'));
    if decimal {
        unsigned
            .parse::<f64>()
            .map_or(f64::NAN, |value| sign * value)
    } else {
        f64::NAN
    }
}

// A "lat,lng" pair, or None when it is malformed or off the globe.
fn parse_point(text: Option<&str>) -> Option<LatLng> {
    let parts: Vec<&str> = text?.split(',').collect();
    if parts.len() > 2 {
        return None;
    }
    let lat = read_number(parts.first().copied());
    let lng = read_number(parts.get(1).copied());
    (lat.is_finite() && lng.is_finite() && lat.abs() <= 90.0 && lng.abs() <= 180.0)
        .then_some(LatLng { lat, lng })
}

fn split_list(text: &str) -> Vec<String> {
    text.split(',')
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

/// What a link's hash carries.
pub fn decode_hash(hash: &str) -> LinkState {
    let params = Params::parse(hash);
    let alt = {
        let index = read_number(params.get("alt"));
        // The web keeps any whole index; one past every card picks none either way.
        (index.is_finite() && index == index.trunc() && index >= 0.0)
            .then_some(index.min(f64::from(u32::MAX)) as u32)
    };
    let camera = params.get("at").and_then(|at| {
        let mut parts = at.split(',');
        let (lat, lng, zoom) = (parts.next(), parts.next(), parts.next());
        let center = parse_point(Some(&format!(
            "{},{}",
            lat.unwrap_or("undefined"),
            lng.unwrap_or("undefined")
        )))?;
        let level = read_number(zoom);
        level.is_finite().then_some(LinkCamera {
            center,
            tile_zoom: level.clamp(0.0, MAX_ZOOM),
        })
    });
    LinkState {
        start: parse_point(params.get("from")),
        dest: parse_point(params.get("to")),
        pin: parse_point(params.get("pin")),
        lens: params
            .get("lens")
            .filter(|id| lens_by_id(id).is_some())
            .map(str::to_owned),
        alt,
        sun: params.get("sun").and_then(Sun::from_word),
        hills: params.get("hills").and_then(Hills::from_word),
        ferries: params
            .has("ferries")
            .then(|| params.get("ferries") != Some("0")),
        camera,
        region: params.get("city").map(str::to_owned),
        pollen_off: params.get("pollen-off").map(split_list),
        query: params
            .get("q")
            .map(|text| text.trim_matches(is_js_space))
            .filter(|text| !text.is_empty())
            .map(str::to_owned),
    }
}

/// The state a `https://scenic.hafa.cc/…#…` link carries; None for any other URL, or a link that
/// carries none of the keys a link reader understands.
pub fn decode_link(url: &str) -> Option<LinkState> {
    let rest = url
        .trim()
        .strip_prefix("https://")
        .or_else(|| url.trim().strip_prefix("http://"))?;
    let (place, hash) = rest.split_once('#')?;
    let host = place.split(['/', '?']).next().unwrap_or_default();
    if !host.eq_ignore_ascii_case("scenic.hafa.cc") {
        return None;
    }
    let params = Params::parse(hash);
    if !LINK_KEYS.iter().any(|key| params.has(key)) {
        return None;
    }
    Some(decode_hash(hash))
}

// JavaScript's `Number(value.toFixed(digits))`, written back as `String` writes it.
fn rounded(value: f64, digits: usize) -> String {
    let value: f64 = crate::js::to_fixed(value, digits).parse().unwrap_or(value);
    if value == 0.0 {
        "0".to_owned()
    } else {
        format!("{value}")
    }
}

fn format_point(point: LatLng) -> String {
    format!(
        "{},{}",
        rounded(point.lat, COORD_DIGITS),
        rounded(point.lng, COORD_DIGITS)
    )
}

/// A link's hash, `#…`, as the web's lens controls compose it: the places, the lens and switches
/// (all of them once a card is chosen, else only what differs from the defaults), then with a
/// camera where to look and the region, and for a lens that prices pollen the trees switched off.
pub fn encode_hash(state: &LinkState, prices_pollen: bool) -> String {
    let mut pairs: Vec<(&str, String)> = Vec::new();
    for (key, point) in [
        ("from", state.start),
        ("to", state.dest),
        ("pin", state.pin),
    ] {
        if let Some(point) = point {
            pairs.push((key, format_point(point)));
        }
    }
    let default = default_lens();
    let lens = state.lens.as_deref().unwrap_or(&default.id);
    let pinned = state.alt.is_some();
    if pinned || lens != default.id {
        pairs.push(("lens", lens.to_owned()));
    }
    if let Some(alt) = state.alt {
        pairs.push(("alt", alt.to_string()));
    }
    let sun = state.sun.unwrap_or_default();
    if pinned || sun != Sun::default() {
        pairs.push(("sun", sun.word().to_owned()));
    }
    let hills = state.hills.unwrap_or_default();
    if pinned || hills != Hills::default() {
        pairs.push(("hills", hills.word().to_owned()));
    }
    let ferries = state.ferries.unwrap_or(true);
    if pinned || !ferries {
        pairs.push(("ferries", if ferries { "1" } else { "0" }.to_owned()));
    }
    if let Some(camera) = state.camera {
        pairs.push((
            "at",
            format!(
                "{},{}",
                format_point(camera.center),
                rounded(camera.tile_zoom, ZOOM_DIGITS)
            ),
        ));
        pairs.push(("city", state.region.clone().unwrap_or_default()));
        if prices_pollen {
            let mut off = state.pollen_off.clone().unwrap_or_default();
            off.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
            pairs.push(("pollen-off", off.join(",")));
        }
    }
    format_hash(&pairs)
}

/// The share link for a state: [`SHARE_ORIGIN`] and [`encode_hash`].
pub fn encode_link(state: &LinkState, prices_pollen: bool) -> String {
    format!("{SHARE_ORIGIN}{}", encode_hash(state, prices_pollen))
}

// Commas unescaped and `=` dropped on valueless keys; both read back identically.
fn format_hash(pairs: &[(&str, String)]) -> String {
    let text = form_encode(pairs).replace("%2C", ",");
    let mut out = String::new();
    for (index, pair) in text.split('&').enumerate() {
        if index > 0 {
            out.push('&');
        }
        out.push_str(pair.strip_suffix('=').unwrap_or(pair));
    }
    if out.is_empty() {
        out
    } else {
        format!("#{out}")
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Deserialize, Debug, Clone, Copy, PartialEq)]
    struct Point {
        lat: f64,
        lng: f64,
    }

    #[derive(Deserialize, Debug, Clone, PartialEq)]
    struct Toggles {
        sun: String,
        hills: String,
        ferries: bool,
    }

    #[derive(Deserialize, Debug, Clone, PartialEq)]
    struct LensState {
        start: Option<Point>,
        dest: Option<Point>,
        pin: Option<Point>,
        lens: String,
        alt: Option<u32>,
        toggles: Toggles,
    }

    #[derive(Deserialize, Debug, Clone, Copy, PartialEq)]
    struct Camera {
        center: Point,
        zoom: f64,
    }

    #[derive(Deserialize, Debug, Clone, PartialEq)]
    #[serde(rename_all = "camelCase")]
    struct View {
        camera: Option<Camera>,
        city: Option<String>,
        pollen_off: Option<Vec<String>>,
    }

    #[derive(Deserialize)]
    struct LensCase {
        hash: String,
        state: LensState,
        #[serde(default)]
        stored: bool,
    }

    #[derive(Deserialize)]
    struct LinkCase {
        hash: String,
        lenses: LensState,
        view: View,
        query: Option<String>,
    }

    #[derive(Deserialize)]
    struct EncodeLens {
        state: LensState,
        hash: String,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct EncodeLink {
        state: LensState,
        camera: Option<Camera>,
        city: String,
        prices_pollen: bool,
        pollen_off: Vec<String>,
        hash: String,
    }

    #[derive(Deserialize)]
    struct Decode {
        lenses: Vec<LensCase>,
        links: Vec<LinkCase>,
    }

    #[derive(Deserialize)]
    struct Encode {
        lenses: Vec<EncodeLens>,
        links: Vec<EncodeLink>,
    }

    #[derive(Deserialize)]
    struct Stored {
        lenses: LensState,
    }

    #[derive(Deserialize)]
    struct Fixture {
        decode: Decode,
        encode: Encode,
        stored: Stored,
        defaults: Stored,
    }

    fn fixture() -> Fixture {
        serde_json::from_str(include_str!("../../../shared/fixtures/url-state.json"))
            .expect("url-state.json")
    }

    fn point(point: Option<Point>) -> Option<LatLng> {
        point.map(|point| LatLng {
            lat: point.lat,
            lng: point.lng,
        })
    }

    // What the app does with a decoded link: fill what it leaves out from the reader's settings.
    fn filled(link: &LinkState, defaults: &LensState) -> LensState {
        let unpoint = |point: Option<LatLng>, fallback: Option<Point>| {
            point
                .map(|point| Point {
                    lat: point.lat,
                    lng: point.lng,
                })
                .or(fallback)
        };
        LensState {
            start: unpoint(link.start, defaults.start),
            dest: unpoint(link.dest, defaults.dest),
            pin: unpoint(link.pin, defaults.pin),
            lens: link.lens.clone().unwrap_or_else(|| defaults.lens.clone()),
            alt: link.alt.or(defaults.alt),
            toggles: Toggles {
                sun: link
                    .sun
                    .map_or_else(|| defaults.toggles.sun.clone(), |sun| sun.word().to_owned()),
                hills: link.hills.map_or_else(
                    || defaults.toggles.hills.clone(),
                    |hills| hills.word().to_owned(),
                ),
                ferries: link.ferries.unwrap_or(defaults.toggles.ferries),
            },
        }
    }

    fn link_of(state: &LensState) -> LinkState {
        LinkState {
            start: point(state.start),
            dest: point(state.dest),
            pin: point(state.pin),
            lens: Some(state.lens.clone()),
            alt: state.alt,
            sun: Sun::from_word(&state.toggles.sun),
            hills: Hills::from_word(&state.toggles.hills),
            ferries: Some(state.toggles.ferries),
            ..LinkState::default()
        }
    }

    #[test]
    fn every_lens_link_reads_as_the_web_reads_it() {
        let fixture = fixture();
        for case in &fixture.decode.lenses {
            let defaults = if case.stored {
                &fixture.stored.lenses
            } else {
                &fixture.defaults.lenses
            };
            assert_eq!(
                filled(&decode_hash(&case.hash), defaults),
                case.state,
                "{}",
                case.hash
            );
        }
        for case in &fixture.decode.links {
            let link = decode_hash(&case.hash);
            assert_eq!(
                filled(&link, &fixture.defaults.lenses),
                case.lenses,
                "{}",
                case.hash
            );
            assert_eq!(
                link.camera.map(|camera| (camera.center, camera.tile_zoom)),
                case.view.camera.map(|camera| (
                    LatLng {
                        lat: camera.center.lat,
                        lng: camera.center.lng
                    },
                    camera.zoom
                )),
                "{}",
                case.hash
            );
            assert_eq!(link.region, case.view.city, "{}", case.hash);
            assert_eq!(link.pollen_off, case.view.pollen_off, "{}", case.hash);
            assert_eq!(link.query, case.query, "{}", case.hash);
        }
    }

    #[test]
    fn every_lens_state_writes_the_web_s_hash() {
        let fixture = fixture();
        for case in &fixture.encode.lenses {
            assert_eq!(encode_hash(&link_of(&case.state), false), case.hash);
        }
        for case in &fixture.encode.links {
            let state = LinkState {
                camera: case.camera.map(|camera| LinkCamera {
                    center: LatLng {
                        lat: camera.center.lat,
                        lng: camera.center.lng,
                    },
                    tile_zoom: camera.zoom,
                }),
                region: Some(case.city.clone()),
                pollen_off: Some(case.pollen_off.clone()),
                ..link_of(&case.state)
            };
            assert_eq!(encode_hash(&state, case.prices_pollen), case.hash);
        }
    }

    #[test]
    fn a_written_link_reads_back() {
        let fixture = fixture();
        for case in &fixture.encode.links {
            let link = decode_link(&format!("{SHARE_ORIGIN}{}", case.hash)).expect("a link");
            assert_eq!(
                encode_hash(&link, case.prices_pollen),
                case.hash,
                "{}",
                case.hash
            );
        }
        assert_eq!(decode_link("https://example.com/#to=40,-74"), None);
        assert_eq!(decode_link("https://scenic.hafa.cc/"), None);
        assert_eq!(decode_link("https://scenic.hafa.cc/#about"), None);
    }

    #[test]
    fn a_number_reads_as_javascript_s_number_does() {
        let read = |text: &str| read_number(Some(text));
        for nan in [
            "--40.75", "+-1", "-+1", "0x+1A", "0x-1A", "0x", "-0x1A", "1_0", "\u{85}1",
        ] {
            assert!(read(nan).is_nan(), "{nan:?}");
        }
        assert_eq!(read("\u{feff} -40.75\u{feff}"), -40.75);
        assert_eq!(read("\u{a0}\u{2028}12\t"), 12.0);
        assert_eq!(read("0x1A"), 26.0);
        assert_eq!(read("0b101"), 5.0);
        assert_eq!(read("0x1FFFFFFFFFFFFFFFF"), 36_893_488_147_419_103_231.0);
        assert_eq!(read("-Infinity"), f64::NEG_INFINITY);
        assert!(read_number(None).is_nan() && read(" ").is_nan());
        let alt = |text: &str| decode_hash(&format!("#to=40.7,-74&alt={text}")).alt;
        assert_eq!(alt("5000000000"), Some(u32::MAX));
        assert_eq!(alt("-0"), Some(0));
        assert_eq!(alt("1.5"), None);
    }

    #[test]
    fn shared_text_is_trimmed_as_javascript_trims() {
        let query = |text: &str| decode_hash(&format!("#q={text}")).query;
        assert_eq!(
            query("%EF%BB%BFPark%20Slope%EF%BB%BF").as_deref(),
            Some("Park Slope")
        );
        assert_eq!(
            query("%C2%85Soho%C2%85").as_deref(),
            Some("\u{85}Soho\u{85}")
        );
        assert_eq!(query("%EF%BB%BF%20"), None);
    }
}
