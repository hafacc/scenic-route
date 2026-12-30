//! Raw CSCL labels ("W 60 ST") made readable ("West 60th Street"); a port of
//! `web/src/routing/street-names.ts`. The graph ships names as published.

use crate::js::js_integer;

// Includes Alameda County's AV, BL etc.; its CRES, CV, PK and PT also occur in NYC, so they're left out.
fn type_word(upper: &str) -> Option<&'static str> {
    Some(match upper {
        "ST" => "Street",
        "AVE" | "AV" => "Avenue",
        "RD" => "Road",
        "DR" => "Drive",
        "BLVD" | "BL" => "Boulevard",
        "PL" => "Place",
        "CT" => "Court",
        "TER" | "TE" => "Terrace",
        "LN" => "Lane",
        "PKWY" | "PW" => "Parkway",
        "EXPY" => "Expressway",
        "HWY" => "Highway",
        "BR" => "Bridge",
        "PLZ" | "PZ" => "Plaza",
        "SQ" => "Square",
        "PROM" => "Promenade",
        "BDWK" => "Boardwalk",
        "TRL" => "Trail",
        "CIR" | "CI" => "Circle",
        "ALY" => "Alley",
        "WY" => "Way",
        "LP" => "Loop",
        "PA" => "Path",
        "WK" => "Walk",
        "CM" => "Common",
        _ => return None,
    })
}

// Expanded only in the first token, so "AVE N" stays "Avenue N" while "W 60 ST" becomes "West ...".
fn directional_word(upper: &str) -> Option<&'static str> {
    match upper {
        "W" => Some("West"),
        "E" => Some("East"),
        "N" => Some("North"),
        "S" => Some("South"),
        _ => None,
    }
}

const SMALL_WORDS: [&str; 9] = ["of", "the", "and", "at", "on", "for", "to", "in", "by"];

/// Whether JavaScript's `\s` (and `String.prototype.trim`) counts a character as white space.
pub(crate) fn is_js_whitespace(character: char) -> bool {
    (character.is_whitespace() && character != '\u{85}') || character == '\u{feff}'
}

fn ordinal(value: f64) -> String {
    let last_two = value % 100.0;
    let last_one = value % 10.0;
    let suffix = if (11.0..=13.0).contains(&last_two) {
        "th"
    } else if last_one == 1.0 {
        "st"
    } else if last_one == 2.0 {
        "nd"
    } else if last_one == 3.0 {
        "rd"
    } else {
        "th"
    };
    format!("{}{suffix}", js_integer(value))
}

// As charAt(0).toUpperCase(): a first character outside the BMP is half a surrogate pair there, so it stays.
fn title_case(token: &str) -> String {
    let mut characters = token.chars();
    match characters.next() {
        None => String::new(),
        Some(first) => {
            let rest = characters.as_str().to_lowercase();
            if first.len_utf16() == 2 {
                format!("{first}{rest}")
            } else {
                format!("{}{rest}", first.to_uppercase())
            }
        }
    }
}

/// Prettifies a raw street label: "W 60 ST" becomes "West 60th Street".
pub fn prettify_street_name(label: &str) -> String {
    let trimmed = label.trim_matches(is_js_whitespace);
    let tokens: Vec<&str> = if trimmed.is_empty() {
        vec![""]
    } else {
        trimmed
            .split(is_js_whitespace)
            .filter(|token| !token.is_empty())
            .collect()
    };
    let words: Vec<String> = tokens
        .iter()
        .enumerate()
        .map(|(index, token)| {
            let upper = token.to_uppercase();
            if index == 0
                && let Some(word) = directional_word(&upper)
            {
                return word.to_owned();
            }
            // A leading "ST" is "Saint" (St Marks Pl); the type "Street" only ever trails ("W 60 ST").
            if index == 0 && upper == "ST" {
                return "Saint".to_owned();
            }
            if let Some(word) = type_word(&upper) {
                return word.to_owned();
            }
            let lower = token.to_lowercase();
            if index > 0 && SMALL_WORDS.contains(&lower.as_str()) {
                return lower;
            }
            // A bare number directly before a street type is a street ordinal ("W 60 ST" -> "60th").
            if !token.is_empty() && token.bytes().all(|byte| byte.is_ascii_digit()) {
                let next_is_type = tokens
                    .get(index + 1)
                    .is_some_and(|next| type_word(&next.to_uppercase()).is_some());
                return if next_is_type {
                    ordinal(token.parse::<f64>().unwrap_or(f64::NAN))
                } else {
                    (*token).to_owned()
                };
            }
            title_case(token)
        })
        .collect();
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prettifies_labels() {
        assert_eq!(prettify_street_name("W 60 ST"), "West 60th Street");
        assert_eq!(prettify_street_name("ST MARKS PL"), "Saint Marks Place");
        assert_eq!(prettify_street_name("AVE N"), "Avenue N");
        assert_eq!(prettify_street_name(" 111 ST "), "111th Street");
        assert_eq!(prettify_street_name("E 22 ST"), "East 22nd Street");
        assert_eq!(
            prettify_street_name("AVENUE OF THE AMERICAS"),
            "Avenue of the Americas"
        );
        assert_eq!(prettify_street_name("ROUTE 9"), "Route 9");
        assert_eq!(prettify_street_name(""), "");
    }
}
