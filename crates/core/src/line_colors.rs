//! Feed route colors as the map draws them: a port of `web/src/overlays/line-colors.ts`. By day the
//! feed's own color; at night lifted in OKLCH to a contrast against the dark land, same hue, chroma
//! cut only to fit sRGB.

use std::collections::HashMap;

use crate::js::js_round;
use crate::overlay_json::{js_hypot, js_hypot_of};
use crate::wash::Theme;

// WCAG contrast every night line reaches against the dark land.
const NIGHT_CONTRAST: f64 = 3.5;
// The dark map's land as measured on screen, a shade over the basemap's earth.
const DARK_LAND: &str = "#2d343e";
// Lines that lift onto a neighbor's night color rise further, each past the ones listed.
const KEPT_APART: [(&str, &[&str]); 4] = [
    ("#08179c", &["#0062cf"]),
    ("#005b95", &["#0099cc"]),
    ("#008547", &["#339933"]),
    ("#bf2b45", &["#ff0000"]),
];
// OKLab distance; the 1/2/3 and B/D/F/M sit about this far apart by day.
const MIN_APART: f64 = 0.12;
const WHITE: &str = "#ffffff";
const BLACK: &str = "#000000";

type Vector = [f64; 3];

// `Number.parseInt` of two hex digits, NaN where they are not hex.
fn channel(hex: &str, at: usize) -> f64 {
    hex.get(at..at + 2)
        .and_then(|digits| u8::from_str_radix(digits, 16).ok())
        .map_or(f64::NAN, f64::from)
}

fn to_linear(channel: f64) -> f64 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn to_gamma(channel: f64) -> f64 {
    if channel <= 0.003_130_8 {
        12.92 * channel
    } else {
        1.055 * channel.powf(1.0 / 2.4) - 0.055
    }
}

fn linear_rgb(hex: &str) -> Vector {
    [1, 3, 5].map(|at| to_linear(channel(hex, at) / 255.0))
}

fn to_hex(linear: Vector) -> String {
    let mut hex = String::from("#");
    for value in linear {
        let byte = js_round(to_gamma(value).clamp(0.0, 1.0) * 255.0) as u8;
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

fn luminance(hex: &str) -> f64 {
    let [red, green, blue] = linear_rgb(hex);
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

/// The WCAG contrast ratio of two colors.
fn contrast(first: &str, second: &str) -> f64 {
    let (first, second) = (luminance(first), luminance(second));
    let (lighter, darker) = if first >= second {
        (first, second)
    } else {
        (second, first)
    };
    (lighter + 0.05) / (darker + 0.05)
}

fn oklab(hex: &str) -> Vector {
    let [red, green, blue] = linear_rgb(hex);
    let long = (0.412_221_470_8 * red + 0.536_332_536_3 * green + 0.051_445_992_9 * blue).cbrt();
    let medium = (0.211_903_498_2 * red + 0.680_699_545_1 * green + 0.107_396_956_6 * blue).cbrt();
    let short = (0.088_302_461_9 * red + 0.281_718_837_6 * green + 0.629_978_700_5 * blue).cbrt();
    [
        0.210_454_255_3 * long + 0.793_617_785 * medium - 0.004_072_046_8 * short,
        1.977_998_495_1 * long - 2.428_592_205 * medium + 0.450_593_709_9 * short,
        0.025_904_037_1 * long + 0.782_771_766_2 * medium - 0.808_675_766 * short,
    ]
}

fn linear_from_oklab([lightness, green_red, blue_yellow]: Vector) -> Vector {
    let long = (lightness + 0.396_337_777_4 * green_red + 0.215_803_757_3 * blue_yellow).powf(3.0);
    let medium =
        (lightness - 0.105_561_345_8 * green_red - 0.063_854_172_8 * blue_yellow).powf(3.0);
    let short = (lightness - 0.089_484_177_5 * green_red - 1.291_485_548 * blue_yellow).powf(3.0);
    [
        4.076_741_662_1 * long - 3.307_711_591_3 * medium + 0.230_969_929_2 * short,
        -1.268_438_004_6 * long + 2.609_757_401_1 * medium - 0.341_319_396_5 * short,
        -0.004_196_086_3 * long - 0.703_418_614_7 * medium + 1.707_614_701 * short,
    ]
}

fn oklab_distance(first: &str, second: &str) -> f64 {
    let [l1, a1, b1] = oklab(first);
    let [l2, a2, b2] = oklab(second);
    js_hypot_of(&[l1 - l2, a1 - a2, b1 - b2])
}

fn in_gamut(linear: Vector) -> bool {
    linear
        .iter()
        .all(|&channel| (-1e-4..=1.0 + 1e-4).contains(&channel))
}

fn from_lch(lightness: f64, chroma: f64, hue: f64) -> String {
    let at = |scale: f64| linear_from_oklab([lightness, scale * hue.cos(), scale * hue.sin()]);
    let mut fits = 0.0;
    let mut spills = chroma;
    if in_gamut(at(chroma)) {
        fits = chroma;
    } else {
        for _ in 0..32 {
            let middle = (fits + spills) / 2.0;
            if in_gamut(at(middle)) {
                fits = middle;
            } else {
                spills = middle;
            }
        }
    }
    to_hex(at(fits))
}

// The darkest same-hue color at or past `target` against the land, or `color` if it is already.
fn lifted(color: &str, target: f64) -> String {
    if contrast(color, DARK_LAND) >= target {
        return color.to_owned();
    }
    let [lightness, green_red, blue_yellow] = oklab(color);
    let chroma = js_hypot(green_red, blue_yellow);
    let hue = blue_yellow.atan2(green_red);
    let mut low = lightness;
    let mut high = 1.0;
    for _ in 0..32 {
        let middle = (low + high) / 2.0;
        if contrast(&from_lch(middle, chroma, hue), DARK_LAND) >= target {
            high = middle;
        } else {
            low = middle;
        }
    }
    from_lch(high, chroma, hue)
}

// The darkest lift of `color` at least MIN_APART from each of `others`' night colors.
fn lifted_apart(color: &str, others: &[&str], target: f64) -> String {
    let neighbors: Vec<String> = others
        .iter()
        .map(|other| night_color(other, target))
        .collect();
    let clear = |candidate: &str| {
        neighbors
            .iter()
            .all(|neighbor| oklab_distance(candidate, neighbor) >= MIN_APART)
    };
    let mut low = target;
    let mut high = 21.0;
    for _ in 0..32 {
        let middle = (low + high) / 2.0;
        if clear(&lifted(color, middle)) {
            high = middle;
        } else {
            low = middle;
        }
    }
    lifted(color, high)
}

fn night_color(color: &str, target: f64) -> String {
    match KEPT_APART.iter().find(|(kept, _)| *kept == color) {
        Some((_, apart)) => lifted_apart(color, apart, target),
        None => lifted(color, target),
    }
}

/// Route colors as the map draws them, each night color worked out once.
#[derive(Default)]
pub struct LineColors {
    night: HashMap<String, String>,
}

impl LineColors {
    /// A feed color (`#rrggbb`) as the line is drawn in `theme`.
    pub fn line(&mut self, color: &str, theme: Theme) -> String {
        match theme {
            Theme::Light => color.to_owned(),
            Theme::Dark => self
                .night
                .entry(color.to_owned())
                .or_insert_with(|| night_color(color, NIGHT_CONTRAST))
                .clone(),
        }
    }

    /// A bullet's letter: the feed's by day; at night white or black, whichever stands further off
    /// the lifted fill.
    pub fn letter(&mut self, color: &str, text_color: &str, theme: Theme) -> String {
        match theme {
            Theme::Light => text_color.to_owned(),
            Theme::Dark => {
                let fill = self.line(color, theme);
                if contrast(&fill, WHITE) >= contrast(&fill, BLACK) {
                    WHITE.to_owned()
                } else {
                    BLACK.to_owned()
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn night_lifts_dark_lines_and_keeps_bright_ones() {
        let mut colors = LineColors::default();
        assert_eq!(colors.line("#08179c", Theme::Light), "#08179c");
        // The web's own night colors for these (subway-stations-nyc in the web's export).
        assert_eq!(colors.line("#08179c", Theme::Dark), "#80a7ff");
        assert_eq!(colors.line("#ffffff", Theme::Dark), "#ffffff");
        assert_eq!(colors.letter("#ee352e", "#ffffff", Theme::Light), "#ffffff");
    }
}
