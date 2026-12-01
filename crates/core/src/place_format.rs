//! The place index's text rules and house numbers, shared by every part of place search: ports
//! web/src/search/search-format.ts and address-format.ts.
//!
//! The builder (web/scripts/search-index.ts) tokenizes with the same rules, so they must never
//! diverge, or names become unfindable.

use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use crate::street_names::is_js_whitespace;

/// Where a SRCH or ADDR coordinate's units are, per degree: 1.1 m north-south.
pub(crate) const COORD_SCALE: f64 = 1e5;

/// Sixteen tokens to a front-coded block of the dictionary.
pub(crate) const DICT_BLOCK: usize = 16;
/// Bytes per restart table entry: the block's entry and postings offsets, u32 each.
pub(crate) const RESTART_BYTES: usize = 8;
/// Longer names count as fifteen words, which only blunts the coverage term.
pub(crate) const MAX_NAME_TOKENS: usize = 15;
/// The places one index can name; a zero place byte means none.
pub(crate) const MAX_PLACES: usize = 255;

pub(crate) const KIND_MASK: u8 = 0x0f;
/// The document names an ADDR street, and its ordinal follows.
pub(crate) const HAS_STREET: u8 = 0x10;
/// The ADDR number pair follows.
pub(crate) const HAS_NUMBER: u8 = 0x20;

pub(crate) const MINOR_SCALE: u32 = 32;

/// What a place-index document is, in the order the file stores it (`DOC_KINDS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlaceKind {
    /// A business or point of interest.
    Place,
    /// A street, filed at the mean of its addresses.
    Street,
    /// A subway or light-rail station.
    Station,
    /// A landmark.
    Landmark,
    /// A work of public art.
    Art,
    /// A historic district.
    HistoricDistrict,
    /// A legacy business.
    LegacyBusiness,
    /// A neighborhood, filed at its middle.
    Neighborhood,
}

impl PlaceKind {
    /// Every kind, in file order.
    pub const ALL: [Self; 8] = [
        Self::Place,
        Self::Street,
        Self::Station,
        Self::Landmark,
        Self::Art,
        Self::HistoricDistrict,
        Self::LegacyBusiness,
        Self::Neighborhood,
    ];

    /// The web's name for the kind, such as `"historic-district"`.
    pub fn id(self) -> &'static str {
        match self {
            Self::Place => "place",
            Self::Street => "street",
            Self::Station => "station",
            Self::Landmark => "landmark",
            Self::Art => "art",
            Self::HistoricDistrict => "historic-district",
            Self::LegacyBusiness => "legacy-business",
            Self::Neighborhood => "neighborhood",
        }
    }

    /// The kind a document's flags byte names, if any.
    pub(crate) fn from_flags(flags: u8) -> Option<Self> {
        Self::ALL.get(usize::from(flags & KIND_MASK)).copied()
    }

    /// Whether the kind is filed at one point standing in for an area.
    pub(crate) fn is_area(self) -> bool {
        matches!(self, Self::Street | Self::Neighborhood)
    }
}

/// The display name's word count (at most 15) and the ADDR place, `None` where there is none.
pub(crate) fn unpack_token_info(token_info: u16) -> (usize, Option<usize>) {
    let place = usize::from(token_info % 256);
    (usize::from(token_info / 256), place.checked_sub(1))
}

/// JavaScript's `String.prototype.trim`.
pub(crate) fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_whitespace)
}

/// The length of a string as JavaScript counts it, in UTF-16 units.
pub(crate) fn js_length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Whether one UTF-16 unit is JavaScript white space; a lone surrogate is not.
pub(crate) fn is_js_space_unit(unit: u16) -> bool {
    char::from_u32(u32::from(unit)).is_some_and(is_js_whitespace)
}

/// JavaScript's `\s`, for patterns that must match exactly what the web's do.
pub(crate) const JS_SPACE: &str =
    r"\t\n\x0B\x0C\r \xA0\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

/// A pattern from the web's, with `{S}` standing for JavaScript's `\s` characters.
pub(crate) fn js_regex(pattern: &str) -> Regex {
    Regex::new(&pattern.replace("{S}", JS_SPACE)).expect("a valid pattern")
}

static COMBINING_MARKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{M}").expect("marks"));
static WORDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{N}]+").expect("words"));

// Stripped, not split on: splitting "Joe's" would make `s` the largest posting list in the corpus.
fn is_apostrophe(character: char) -> bool {
    matches!(character, '\'' | '‘' | '’' | 'ʼ' | '`')
}

/// Compatibility-decomposed, marks and apostrophes dropped, lower case.
pub fn normalize_text(text: &str) -> String {
    let decomposed: String = text.nfkd().collect();
    COMBINING_MARKS
        .replace_all(&decomposed, "")
        .chars()
        .filter(|character| !is_apostrophe(*character))
        .collect::<String>()
        .to_lowercase()
}

/// The words search matches on: runs of letters and digits of the normalized text.
pub fn tokenize(text: &str) -> Vec<String> {
    WORDS
        .find_iter(&normalize_text(text))
        .map(|word| word.as_str().to_owned())
        .collect()
}

const CARDINALS: [&str; 20] = [
    "",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];

const ORDINALS: [&str; 20] = [
    "",
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "sixth",
    "seventh",
    "eighth",
    "ninth",
    "tenth",
    "eleventh",
    "twelfth",
    "thirteenth",
    "fourteenth",
    "fifteenth",
    "sixteenth",
    "seventeenth",
    "eighteenth",
    "nineteenth",
];

const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];

const TEN_ORDINALS: [&str; 10] = [
    "",
    "",
    "twentieth",
    "thirtieth",
    "fortieth",
    "fiftieth",
    "sixtieth",
    "seventieth",
    "eightieth",
    "ninetieth",
];

/// The highest numbered street either city has, plus room: New York files a West 271st.
const MAX_ORDINAL: f64 = 999.0;

/// A street number spelled out as an ordinal ("twenty", "first"); empty outside 1 to 999.
pub(crate) fn ordinal_words(value: f64) -> Vec<&'static str> {
    if value.fract() != 0.0 || !(1.0..=MAX_ORDINAL).contains(&value) {
        return Vec::new();
    }
    let value = value as usize;
    let hundreds = value / 100;
    let rest = value % 100;
    let mut words = Vec::new();
    if hundreds > 0 {
        words.push(CARDINALS[hundreds]);
        words.push(if rest == 0 { "hundredth" } else { "hundred" });
    }
    if rest > 0 && rest < 20 {
        words.push(ORDINALS[rest]);
    } else if rest >= 20 {
        let (tens, unit) = (rest / 10, rest % 10);
        if unit == 0 {
            words.push(TEN_ORDINALS[tens]);
        } else {
            words.push(TENS[tens]);
            words.push(ORDINALS[unit]);
        }
    }
    words
}

/// The number a word writes, with or without its ordinal suffix ("5", "5th").
pub(crate) fn ordinal_value(word: &str) -> Option<f64> {
    let digits = ["st", "nd", "rd", "th"]
        .iter()
        .find_map(|suffix| word.strip_suffix(suffix))
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .or_else(|| {
            (!word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit())).then_some(word)
        })?;
    digits.parse().ok()
}

/// A name with its numbers spelled out, or `None` if it has none.
pub(crate) fn spelled_ordinals(words: &[String]) -> Option<Vec<String>> {
    let mut spelled = Vec::new();
    let mut numbered = false;
    for word in words {
        let as_words = ordinal_value(word).map(ordinal_words).unwrap_or_default();
        if as_words.is_empty() {
            spelled.push(word.clone());
        } else {
            spelled.extend(as_words.iter().map(|word| (*word).to_owned()));
            numbered = true;
        }
    }
    numbered.then_some(spelled)
}

/// A house number: "12-34" is major 12, minor 34; "269B" is major 269, suffix 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HouseNumber {
    /// The number, or Queens' block before the hyphen.
    pub major: u32,
    /// Queens' number after the hyphen; 0 where there is none.
    pub minor: u32,
    /// 0 for none, 1 to 26 for A to Z.
    pub suffix: u32,
}

impl HouseNumber {
    /// The number as a sign writes it: "12-34", "269B".
    pub fn format(&self) -> String {
        let digits = if self.minor > 0 {
            format!("{}-{}", self.major, self.minor)
        } else {
            self.major.to_string()
        };
        match char::from_u32(64 + self.suffix).filter(|_| self.suffix > 0) {
            Some(letter) => format!("{digits}{letter}"),
            None => digits,
        }
    }

    /// Reads "12-34", "269B" or "269 b"; `None` for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
            js_regex(r"^([0-9]{1,7})(?:[{S}]*-[{S}]*([0-9]{1,4}))?[{S}]*([A-Za-z])?$")
        });
        let found = NUMBER.captures(js_trim(text))?;
        Some(Self {
            major: found[1].parse().ok()?,
            minor: found
                .get(2)
                .map_or(Some(0), |minor| minor.as_str().parse().ok())?,
            suffix: found.get(3).map_or(0, |letter| {
                u32::from(letter.as_str().as_bytes()[0].to_ascii_uppercase()) - 64
            }),
        })
    }

    /// The minor number and suffix packed as ADDR and SRCH store them.
    #[cfg(test)]
    pub(crate) fn extra(&self) -> u32 {
        self.minor * MINOR_SCALE + self.suffix
    }

    /// A number from its major part and packed extra.
    pub(crate) fn unpack(major: u32, extra: u32) -> Self {
        Self {
            major,
            minor: extra / MINOR_SCALE,
            suffix: extra % MINOR_SCALE,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_tokenized_as_it_would_be_typed() {
        assert_eq!(tokenize("Café Grumpy"), ["cafe", "grumpy"]);
        assert_eq!(tokenize("Joe's Pizza"), ["joes", "pizza"]);
        assert_eq!(tokenize("  "), Vec::<String>::new());
        assert_eq!(tokenize("ＡＢＣ 5th-Ave"), ["abc", "5th", "ave"]);
    }

    #[test]
    fn house_numbers_read_and_write_as_signs_do() {
        let queens = HouseNumber::parse("12 - 34").expect("a number");
        assert_eq!((queens.major, queens.minor, queens.suffix), (12, 34, 0));
        assert_eq!(queens.format(), "12-34");
        let lettered = HouseNumber::parse(" 269b ").expect("a number");
        assert_eq!(lettered.format(), "269B");
        assert_eq!(HouseNumber::parse("12345678"), None);
        assert_eq!(HouseNumber::parse("B"), None);
    }

    #[test]
    fn ordinals_are_spelled_out() {
        assert_eq!(ordinal_words(5.0), ["fifth"]);
        assert_eq!(ordinal_words(21.0), ["twenty", "first"]);
        assert_eq!(ordinal_words(100.0), ["one", "hundredth"]);
        assert_eq!(ordinal_words(271.0), ["two", "hundred", "seventy", "first"]);
        assert_eq!(ordinal_words(1000.0), Vec::<&str>::new());
        assert_eq!(ordinal_value("5th"), Some(5.0));
        assert_eq!(ordinal_value("th"), None);
        assert_eq!(ordinal_value("5x"), None);
    }
}
