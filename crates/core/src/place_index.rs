//! Queries SRCH, every name in a region, ranked against the region's ADDR doors: ports
//! web/src/search/search-query.ts.
//!
//! Layout (web/src/search/search-format.ts), LEB128 varints: "SRCH", a format byte, the category
//! blob, the documents in Hilbert order (name, flags, word count and ADDR place, prominence,
//! category, zigzagged coordinate deltas, then the street and number where the flags say), and a
//! dictionary of tokens front-coded in blocks of sixteen behind a fixed-width restart table, each
//! with its posting list of ascending document ids.

use std::collections::{HashMap, HashSet};

use crate::error::DecodeError;
use crate::place_addresses::{
    AddressIndex, AddressQuery, find_number, parse_address_query, read_blob,
};
use crate::place_dictionary::{
    TokenDictionary, fuzzy_matches, max_edit_distance, reaches_within_edits, read_varint, unzigzag,
};
use crate::place_format::{
    COORD_SCALE, HAS_NUMBER, HAS_STREET, HouseNumber, MAX_NAME_TOKENS, MAX_PLACES, PlaceKind,
    RESTART_BYTES, is_js_space_unit, js_length, spelled_ordinals, tokenize, unpack_token_info,
};
use crate::snap::LatLng;

const SEARCH_MAGIC: &[u8; 4] = b"SRCH";
const SEARCH_FORMAT: u8 = 2;

/// One letter of a name matches half a city.
pub(crate) const MIN_QUERY_CHARS: usize = 2;

// Past eight the intersection is already tiny; eight is also the width of the per-document byte mask.
const MAX_QUERY_TOKENS: usize = 8;

/// The hits a query asks for unless it says otherwise.
pub const DEFAULT_LIMIT: usize = 20;

// Names are decoded only for this pool, where the order bonuses can still reorder it.
const POOL_FACTOR: usize = 4;
// Wider after a correction, whose matches may double up on one name word the cheap order can't see.
const FUZZY_POOL_FACTOR: usize = 4;

// Fixed point, as the web's accumulators are a Uint16Array.
const QUALITY_SCALE: f64 = 1000.0;

const EXACT_QUALITY: f64 = 1.0;
const PREFIX_FLOOR: f64 = 0.8;
const PREFIX_SPAN: f64 = 0.2;
const INNER_PREFIX_QUALITY: f64 = 0.7;
const RELAXED_PENALTY: f64 = 0.4;
const STREET_QUALITY: f64 = 0.6;

const COVERAGE_EXPONENT: f64 = 0.3;
const FIRST_WORD_BONUS: f64 = 1.1;
const OPENING_BONUS: f64 = 1.15;
const WHOLE_NAME_BONUS: f64 = 1.15;

const PROMINENCE_FLOOR: f64 = 0.3;
const PROMINENCE_SPAN: f64 = 0.7;
const PROMINENCE_MAX: f64 = 255.0;

const DISTANCE_FLOOR: f64 = 0.25;
const DISTANCE_SPAN: f64 = 0.75;
const DISTANCE_SCALE_METERS: f64 = 1500.0;

const NAMED_DISTANCE_FLOOR: f64 = 0.6;
const NAMED_DISTANCE_SPAN: f64 = 0.4;

// A bare street or neighborhood name wants the area, not the places named after it.
const WHOLE_AREA_PROMINENCE: f64 = 255.0;

const METERS_PER_DEGREE: f64 = 111_320.0;

// An exact number on a fully named street tops the scale; a near miss or a prefix like "5 Av" doesn't.
const EXACT_ADDRESS_PROMINENCE: f64 = 255.0;
const NEAREST_ADDRESS_PROMINENCE: f64 = 60.0;

// "100 av" names every avenue, so cap how many streets' addresses are decoded.
const MAX_SCANNED_STREETS: usize = 24;

// Misspellings scale the would-be prefix quality down, so they only add answers below correct ones.
const EDIT_PENALTY: [f64; 3] = [1.0, 0.55, 0.3];

/// How much a document's prominence lifts it, 0.3 to 1.
pub(crate) fn prominence_factor(prominence: f64) -> f64 {
    PROMINENCE_FLOOR + (PROMINENCE_SPAN * prominence) / PROMINENCE_MAX
}

/// How much distance from the center lowers a document, 1 down to 0.25.
pub(crate) fn distance_factor(meters: f64) -> f64 {
    DISTANCE_FLOOR + DISTANCE_SPAN * libm::exp(-meters / DISTANCE_SCALE_METERS)
}

/// The distance curve flattened onto the named-exactly range, 1 down to 0.6.
pub(crate) fn named_distance_factor(meters: f64) -> f64 {
    NAMED_DISTANCE_FLOOR
        + (NAMED_DISTANCE_SPAN * (distance_factor(meters) - DISTANCE_FLOOR)) / DISTANCE_SPAN
}

/// A ranked name match (`SearchHit`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SearchHit {
    pub doc: usize,
    pub kind: PlaceKind,
    pub name: String,
    pub lat: f64,
    pub lng: f64,
    pub score: f64,
    /// The match-quality part of the score, before prominence and distance.
    pub text: f64,
    pub category: Option<String>,
    pub place_index: Option<usize>,
    pub street_index: Option<usize>,
    pub number: Option<HouseNumber>,
}

/// A region's SRCH file, decoded into per-document columns.
pub(crate) struct SearchIndex {
    bytes: Vec<u8>,
    categories: Vec<String>,
    pub doc_count: usize,
    name_offset: Vec<u32>,
    name_length: Vec<u32>,
    pub kinds: Vec<PlaceKind>,
    kind_flags: Vec<u8>,
    token_info: Vec<u16>,
    pub prominence: Vec<u8>,
    category: Vec<u32>,
    pub lat_units: Vec<i32>,
    pub lng_units: Vec<i32>,
    payload: Vec<u32>,
    // Mean of each ADDR place's documents; where a query ending in a borough is measured from.
    place_centers: Vec<Option<LatLng>>,
    token_count: usize,
    restart_count: usize,
    restart_start: usize,
    dict_start: usize,
    postings_start: usize,
}

/// Per-query tallies; `touched` lists the documents reached.
struct Accumulators {
    // One bit per query word; also dedups several tokens under one prefix reaching one document.
    matched: Vec<u8>,
    hit_count: Vec<u8>,
    quality: Vec<u16>,
    touched: Vec<usize>,
}

#[derive(Clone, Copy)]
struct Match {
    postings: usize,
    posting_count: usize,
    quality: f64,
}

// `edits` is zero until the fuzzy pass runs, and for words too short for it.
struct QueryWord {
    text: String,
    bytes: Vec<u8>,
    // Fixed per word, so the fuzzy pass lands on the bit the first pass used.
    mark: u32,
    last: bool,
    edits: usize,
    matches: Vec<Match>,
}

impl QueryWord {
    // The dictionary's rule, fuzzy included; else a corrected word claims nothing and doubling returns.
    fn reaches(&self, name_word: &str) -> bool {
        name_word.starts_with(self.text.as_str())
            || (self.edits > 0
                && reaches_within_edits(&self.bytes, name_word.as_bytes(), self.edits))
    }
}

#[derive(Clone, Copy)]
struct Candidate {
    doc: usize,
    score: f64,
    // Snapshots of the accumulators, taken before the pool is rescored.
    quality: f64,
    named: usize,
    linked: usize,
    meters: f64,
}

fn meters_between(at: LatLng, center: LatLng) -> f64 {
    let north = at.lat - center.lat;
    let east = (at.lng - center.lng) * libm::cos((center.lat * std::f64::consts::PI) / 180.0);
    (north * north + east * east).sqrt() * METERS_PER_DEGREE
}

// The web's `right.score - left.score || …`: `None` where the difference is falsy, so the next key decides.
fn compare_scores(left: f64, right: f64) -> Option<std::cmp::Ordering> {
    let difference = right - left;
    if difference == 0.0 || difference.is_nan() {
        None
    } else if difference < 0.0 {
        Some(std::cmp::Ordering::Less)
    } else {
        Some(std::cmp::Ordering::Greater)
    }
}

// Past the cap keep the longest words, and always the last, which is the one being typed.
fn query_tokens(text: &str) -> Vec<String> {
    let mut tokens = tokenize(text);
    if tokens.len() <= MAX_QUERY_TOKENS {
        return tokens;
    }
    let last = tokens.pop().unwrap_or_default();
    tokens.sort_by_key(|token| std::cmp::Reverse(js_length(token)));
    tokens.truncate(MAX_QUERY_TOKENS - 1);
    tokens.push(last);
    tokens
}

fn text_score(
    quality: f64,  // summed over the query's words, each at the best it matched
    named: i64,    // query words the name answered, less any that doubled up
    linked: usize, // query words the street the document sits on answered
    query_words: usize,
    name_words: usize,
) -> f64 {
    let coverage = (named as f64 / name_words.max(1) as f64).min(1.0);
    ((quality + linked as f64 * STREET_QUALITY) / query_words as f64)
        * libm::pow(coverage, COVERAGE_EXPONENT)
        * if named + linked as i64 == query_words as i64 {
            1.0
        } else {
            RELAXED_PENALTY
        }
}

// Every query word on a distinct name word, from the first, only the last a prefix (5th Av vs 57th).
// Before names are decoded it can only overstate, which is the side the pool must err on.
fn named_whole_area(
    kind: PlaceKind,
    named: i64,
    quality: f64,
    leads: bool,
    query_words: usize,
    name_words: usize,
) -> bool {
    kind.is_area()
        && named == query_words as i64
        && named == name_words as i64
        && leads
        && quality >= (query_words as f64 - 1.0) * EXACT_QUALITY + PREFIX_FLOOR
}

// Streets also read spelled out, as indexed, so "fifth avenue" names all of 5th Ave but not 55th Ave.
// A place asked for in full but for its "The", which few type: "Bronx Zoo" is The Bronx Zoo.
fn spellings_of(kind: PlaceKind, name: &str, query_words: usize) -> Vec<Vec<String>> {
    let words = tokenize(name);
    let second = if kind == PlaceKind::Street {
        spelled_ordinals(&words)
    } else if words.len() == query_words + 1 && words[0] == "the" {
        Some(words[1..].to_vec())
    } else {
        None
    };
    match second {
        Some(second) => vec![words, second],
        None => vec![words],
    }
}

// Whether the name starts with what was typed, corrections included and only the last word unfinished.
fn opens_name(query_words: &[QueryWord], name_words: &[String]) -> bool {
    query_words.len() <= name_words.len()
        && query_words.iter().zip(name_words).all(|(query, name)| {
            query.reaches(name)
                && (query.last || js_length(name).abs_diff(js_length(&query.text)) <= query.edits)
        })
}

// Query words that only matched a name word another query word claimed ("shake sh" on "Shake Top").
// Kuhn's augmenting-path matching over the decoded name, since the index stores no word positions.
fn doubled_words(query_words: &[QueryWord], name_words: &[String]) -> usize {
    let reaches = |word: usize, name: usize| query_words[word].reaches(&name_words[name]);
    fn claim(
        word: usize,
        reaches: &dyn Fn(usize, usize) -> bool,
        taken_by: &mut [Option<usize>],
        walked: &mut [bool],
    ) -> bool {
        for name in 0..taken_by.len() {
            if walked[name] || !reaches(word, name) {
                continue;
            }
            walked[name] = true;
            let free = match taken_by[name] {
                None => true,
                Some(holder) => claim(holder, reaches, taken_by, walked),
            };
            if free {
                taken_by[name] = Some(word);
                return true;
            }
        }
        false
    }
    let mut taken_by = vec![None; name_words.len()];
    let mut walked = vec![false; name_words.len()];
    let mut reached = 0;
    let mut paired = 0;
    for word in 0..query_words.len() {
        if !(0..name_words.len()).any(|name| reaches(word, name)) {
            continue; // this word is answered by something other than the name, or by nothing
        }
        reached += 1;
        walked.fill(false);
        if claim(word, &reaches, &mut taken_by, &mut walked) {
            paired += 1;
        }
    }
    reached - paired
}

// Cheapest first, so pricier lists are walked once most documents have already failed out.
fn by_mass(words: &[QueryWord]) -> Vec<&QueryWord> {
    let mut ordered: Vec<&QueryWord> = words.iter().collect();
    ordered.sort_by_key(|word| {
        word.matches
            .iter()
            .map(|found| found.posting_count)
            .sum::<usize>()
    });
    ordered
}

/// A query for [`SearchIndex::search_names`].
pub(crate) struct SearchRequest<'a> {
    pub text: &'a str,
    pub center: LatLng,
    pub limit: usize,
    /// Which kinds may be answers; every kind is still matched, since the street link reads streets.
    pub kinds: Option<&'a [PlaceKind]>,
}

impl SearchIndex {
    /// Decodes an ungzipped SRCH file.
    pub fn decode(bytes: Vec<u8>) -> Result<Self, DecodeError> {
        if bytes.get(..4) != Some(SEARCH_MAGIC.as_slice()) {
            return Err(DecodeError::BadMagic { expected: "SRCH" });
        }
        let format = bytes.get(4).copied().unwrap_or(0);
        if format != SEARCH_FORMAT {
            return Err(DecodeError::UnsupportedVersion {
                format: "SRCH",
                found: u32::from(format),
                supported: u32::from(SEARCH_FORMAT),
            });
        }
        let truncated = DecodeError::Truncated { what: "SRCH" };
        let mut cursor = SEARCH_MAGIC.len() + 1;
        let categories = read_blob(&bytes, &mut cursor);
        let doc_count = read_varint(&bytes, &mut cursor) as usize;
        if doc_count > bytes.len() {
            return Err(truncated);
        }

        let mut name_offset = Vec::with_capacity(doc_count);
        let mut name_length = Vec::with_capacity(doc_count);
        let mut kinds = Vec::with_capacity(doc_count);
        let mut kind_flags = Vec::with_capacity(doc_count);
        let mut token_info = Vec::with_capacity(doc_count);
        let mut prominence = Vec::with_capacity(doc_count);
        let mut category = Vec::with_capacity(doc_count);
        let mut lat_units = Vec::with_capacity(doc_count);
        let mut lng_units = Vec::with_capacity(doc_count);
        let mut payload = Vec::with_capacity(doc_count);

        let mut place_lat = vec![0.0; MAX_PLACES];
        let mut place_lng = vec![0.0; MAX_PLACES];
        let mut place_count = vec![0.0; MAX_PLACES];

        let mut lat: i64 = 0;
        let mut lng: i64 = 0;
        for doc in 0..doc_count {
            let length = read_varint(&bytes, &mut cursor) as usize;
            name_offset.push(cursor as u32);
            name_length.push(length as u32);
            cursor = cursor.saturating_add(length);
            let header = bytes
                .get(cursor..cursor.saturating_add(4))
                .ok_or(truncated.clone())?;
            let flags = header[0];
            kinds.push(PlaceKind::from_flags(flags).ok_or_else(|| {
                DecodeError::Invalid(format!("SRCH document {doc} has an unknown kind {flags}"))
            })?);
            kind_flags.push(flags);
            token_info.push(u16::from(header[1]) * 256 + u16::from(header[2]));
            prominence.push(header[3]);
            cursor += 4;
            category.push(read_varint(&bytes, &mut cursor) as u32);
            lat += unzigzag(read_varint(&bytes, &mut cursor));
            lng += unzigzag(read_varint(&bytes, &mut cursor));
            lat_units.push(lat as i32);
            lng_units.push(lng as i32);
            if let (_, Some(place)) = unpack_token_info(token_info[doc]) {
                place_lat[place] += lat as f64;
                place_lng[place] += lng as f64;
                place_count[place] += 1.0;
            }
            if flags & (HAS_STREET | HAS_NUMBER) != 0 {
                payload.push(cursor as u32);
                if flags & HAS_STREET != 0 {
                    read_varint(&bytes, &mut cursor);
                }
                if flags & HAS_NUMBER != 0 && read_varint(&bytes, &mut cursor) % 2 == 1 {
                    read_varint(&bytes, &mut cursor);
                }
            } else {
                payload.push(0);
            }
            if cursor > bytes.len() {
                return Err(truncated);
            }
        }

        let token_count = read_varint(&bytes, &mut cursor) as usize;
        let dict_bytes = read_varint(&bytes, &mut cursor) as usize;
        let restart_count = read_varint(&bytes, &mut cursor) as usize;
        let restart_start = cursor;
        let dict_start = restart_count
            .checked_mul(RESTART_BYTES)
            .and_then(|table| restart_start.checked_add(table))
            .ok_or(truncated.clone())?;
        let postings_start = dict_start
            .checked_add(dict_bytes)
            .ok_or(truncated.clone())?;
        if postings_start > bytes.len() {
            return Err(truncated);
        }
        let place_centers = (0..MAX_PLACES)
            .map(|place| {
                (place_count[place] != 0.0).then(|| LatLng {
                    lat: place_lat[place] / place_count[place] / COORD_SCALE,
                    lng: place_lng[place] / place_count[place] / COORD_SCALE,
                })
            })
            .collect();

        Ok(Self {
            bytes,
            categories,
            doc_count,
            name_offset,
            name_length,
            kinds,
            kind_flags,
            token_info,
            prominence,
            category,
            lat_units,
            lng_units,
            payload,
            place_centers,
            token_count,
            restart_count,
            restart_start,
            dict_start,
            postings_start,
        })
    }

    pub(crate) fn dictionary(&self) -> TokenDictionary<'_> {
        TokenDictionary {
            bytes: &self.bytes,
            restart_start: self.restart_start,
            token_count: self.token_count,
            dict_start: self.dict_start,
            postings_start: self.postings_start,
        }
    }

    /// A document's display name.
    pub fn doc_name(&self, doc: usize) -> String {
        let start = self.name_offset[doc] as usize;
        let end = (start + self.name_length[doc] as usize).min(self.bytes.len());
        String::from_utf8_lossy(&self.bytes[start.min(end)..end]).into_owned()
    }

    /// A document's position.
    pub fn doc_at(&self, doc: usize) -> LatLng {
        LatLng {
            lat: f64::from(self.lat_units[doc]) / COORD_SCALE,
            lng: f64::from(self.lng_units[doc]) / COORD_SCALE,
        }
    }

    /// The ADDR place a document is in.
    pub fn doc_place(&self, doc: usize) -> Option<usize> {
        unpack_token_info(self.token_info[doc]).1
    }

    // Decoded only for shown results; most documents have neither, hence an offset not two arrays.
    fn doc_payload(&self, doc: usize) -> (Option<usize>, Option<HouseNumber>) {
        let flags = self.kind_flags[doc];
        let mut offset = self.payload[doc] as usize;
        if offset == 0 {
            return (None, None);
        }
        let street =
            (flags & HAS_STREET != 0).then(|| read_varint(&self.bytes, &mut offset) as usize);
        if flags & HAS_NUMBER == 0 {
            (street, None)
        } else {
            let packed = read_varint(&self.bytes, &mut offset);
            let extra = if packed % 2 == 1 {
                read_varint(&self.bytes, &mut offset)
            } else {
                0
            };
            (
                street,
                Some(HouseNumber::unpack((packed / 2) as u32, extra as u32)),
            )
        }
    }

    // Just the street ordinal, without decoding the number.
    fn doc_street_index(&self, doc: usize) -> Option<usize> {
        let mut offset = self.payload[doc] as usize;
        if offset == 0 || self.kind_flags[doc] & HAS_STREET == 0 {
            None
        } else {
            Some(read_varint(&self.bytes, &mut offset) as usize)
        }
    }

    fn meters_from(&self, doc: usize, center: LatLng) -> f64 {
        meters_between(self.doc_at(doc), center)
    }

    fn better_than(&self, left: (usize, f64), right: (usize, f64)) -> std::cmp::Ordering {
        let (left_doc, left_score) = left;
        let (right_doc, right_score) = right;
        compare_scores(left_score, right_score).unwrap_or_else(|| {
            self.prominence[right_doc]
                .cmp(&self.prominence[left_doc])
                .then(self.name_length[left_doc].cmp(&self.name_length[right_doc]))
                .then(left_doc.cmp(&right_doc))
        })
    }

    fn place_factor(&self, doc: usize, meters: f64, whole_area: bool) -> f64 {
        if whole_area {
            prominence_factor(WHOLE_AREA_PROMINENCE) * named_distance_factor(meters)
        } else {
            prominence_factor(f64::from(self.prominence[doc])) * distance_factor(meters)
        }
    }

    // The tokens carrying a prefix are a contiguous run; only the block the search lands in is decoded.
    fn expand(&self, prefix: &[u8], last: bool) -> Vec<Match> {
        let dictionary = self.dictionary();
        let mut block = 0;
        let mut low: i64 = 0;
        let mut high = self.restart_count as i64 - 1;
        while low <= high {
            let middle = (low + high) / 2;
            // Strictly less: the entry before a block that starts with the prefix can carry it too.
            if dictionary.block_token(middle as usize) < prefix {
                block = middle as usize;
                low = middle + 1;
            } else {
                high = middle - 1;
            }
        }

        let mut matches = Vec::new();
        let mut cursor = dictionary.cursor_at(block);
        while dictionary.step(&mut cursor) {
            dictionary.token(&mut cursor);
            let token = &cursor.token[..cursor.length];
            let shared = token.len().min(prefix.len());
            let order =
                token[..shared]
                    .cmp(&prefix[..shared])
                    .then(if token.len() < prefix.len() {
                        std::cmp::Ordering::Less
                    } else {
                        std::cmp::Ordering::Equal
                    });
            match order {
                std::cmp::Ordering::Greater => break,
                std::cmp::Ordering::Equal => {
                    let quality = if cursor.length == prefix.len() {
                        EXACT_QUALITY
                    } else if last {
                        PREFIX_FLOOR + (PREFIX_SPAN * prefix.len() as f64) / cursor.length as f64
                    } else {
                        INNER_PREFIX_QUALITY
                    };
                    matches.push(Match {
                        postings: cursor.posting,
                        posting_count: cursor.posting_count,
                        quality,
                    });
                }
                std::cmp::Ordering::Less => {}
            }
        }
        // Descending, so the first posting to reach a document is its best from this query token.
        matches.sort_by(|left, right| {
            compare_scores(left.quality, right.quality).unwrap_or(std::cmp::Ordering::Equal)
        });
        matches
    }

    // Tokens within an edit or two; zero-edit hits are prefix matches `expand` already returned.
    fn fuzzy_expand(&self, token: &[u8], last: bool, distance: usize) -> Vec<Match> {
        fuzzy_matches(&self.dictionary(), token, distance)
            .into_iter()
            .filter(|near| near.distance != 0)
            .map(|near| Match {
                postings: near.postings,
                posting_count: near.posting_count,
                quality: (if last {
                    PREFIX_FLOOR
                        + (PREFIX_SPAN * near.matched_length as f64) / near.token_length as f64
                } else {
                    INNER_PREFIX_QUALITY
                }) * EDIT_PENALTY[near.distance],
            })
            .collect()
    }

    // Collects each document into `candidates` as it completes the query.
    // Reruns get only corrections: a document keeps its first quality, which is its best.
    fn accumulate(
        &self,
        words: &[&QueryWord],
        query_words: usize,
        tallies: &mut Accumulators,
        candidates: &mut Vec<usize>,
    ) {
        for word in words {
            let mark = 1u8 << word.mark;
            for found in &word.matches {
                let mut cursor = found.postings;
                let points = crate::js::js_round(found.quality * QUALITY_SCALE) as u16;
                let mut doc = 0usize;
                for _ in 0..found.posting_count {
                    doc += read_varint(&self.bytes, &mut cursor) as usize;
                    let Some(matched) = tallies.matched.get_mut(doc) else {
                        break;
                    };
                    if *matched & mark != 0 {
                        continue;
                    }
                    if *matched == 0 {
                        tallies.touched.push(doc);
                    }
                    *matched |= mark;
                    tallies.hit_count[doc] += 1;
                    tallies.quality[doc] = tallies.quality[doc].wrapping_add(points);
                    if usize::from(tallies.hit_count[doc]) == query_words {
                        candidates.push(doc);
                    }
                }
            }
        }
    }

    // Places whose missing query words their street matched, and how many: "Katz's Deli E Houston St".
    fn street_linked(
        &self,
        tallies: &Accumulators,
        token_count: usize,
        every_token: u8,
    ) -> Vec<(usize, usize)> {
        let mut linked = Vec::new();
        if token_count < 2 {
            return linked; // one word cannot be split between a name and a street
        }
        let mut streets: HashMap<usize, u8> = HashMap::new();
        for &doc in &tallies.touched {
            if self.kinds[doc] == PlaceKind::Street {
                if tallies.matched[doc] == every_token {
                    // The query was a street name; lending it to every shop on the street would bury the street.
                    return linked;
                }
                if let Some(street) = self.doc_street_index(doc) {
                    *streets.entry(street).or_insert(0) |= tallies.matched[doc];
                }
            }
        }
        if streets.is_empty() {
            return linked;
        }
        // No street at all fills this document's gaps, which settles most without a lookup.
        let any_street = streets.values().fold(0, |union, words| union | words);
        for &doc in &tallies.touched {
            let matched = tallies.matched[doc];
            if matched == every_token || matched | any_street != every_token {
                continue; // the name answered the whole query on its own, or nothing can
            }
            let street = self
                .doc_street_index(doc)
                .and_then(|street| streets.get(&street));
            if let Some(&street) = street
                && matched | street == every_token
            {
                linked.push((doc, (every_token & !matched).count_ones() as usize));
            }
        }
        linked
    }

    /// The ranked documents matching a query (`searchNames`).
    pub fn search_names(&self, request: &SearchRequest<'_>) -> Vec<SearchHit> {
        let SearchRequest {
            text,
            center,
            limit,
            kinds,
        } = *request;
        let tokens = query_tokens(text);
        if js_length(&tokens.concat()) < MIN_QUERY_CHARS {
            return Vec::new();
        }
        let wanted: Option<HashSet<PlaceKind>> = kinds.map(|kinds| kinds.iter().copied().collect());
        let mut query_words: Vec<QueryWord> = tokens
            .iter()
            .enumerate()
            .map(|(position, token)| {
                let bytes = token.as_bytes().to_vec();
                let last = position == tokens.len() - 1;
                let matches = self.expand(&bytes, last);
                QueryWord {
                    text: token.clone(),
                    bytes,
                    mark: position as u32,
                    last,
                    edits: 0,
                    matches,
                }
            })
            .collect();

        let mut tallies = Accumulators {
            matched: vec![0; self.doc_count],
            hit_count: vec![0; self.doc_count],
            quality: vec![0; self.doc_count],
            touched: Vec::new(),
        };
        let every_token = ((1u32 << query_words.len()) - 1) as u8;
        let mut candidates: Vec<usize> = Vec::new();
        self.accumulate(
            &by_mass(&query_words),
            tokens.len(),
            &mut tallies,
            &mut candidates,
        );
        // Few results, so try corrections; rerun since one can complete a document a correct word reached.
        let mut corrected = false;
        if candidates.len() < limit {
            for word in &mut query_words {
                let edits = max_edit_distance(word.bytes.len());
                word.matches = if edits == 0 {
                    Vec::new()
                } else {
                    let mut matches = self.fuzzy_expand(&word.bytes, word.last, edits);
                    matches.sort_by(|left, right| {
                        compare_scores(left.quality, right.quality)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    });
                    matches
                };
                if !word.matches.is_empty() {
                    word.edits = edits;
                    corrected = true;
                }
            }
            if corrected {
                self.accumulate(
                    &by_mass(&query_words),
                    tokens.len(),
                    &mut tallies,
                    &mut candidates,
                );
            }
        }
        let via_street = self.street_linked(&tallies, tokens.len(), every_token);
        let via_street_words: HashMap<usize, usize> = via_street.iter().copied().collect();
        candidates.extend(via_street.iter().map(|&(doc, _)| doc));
        // Allow one missing word, which keeps "joes pizza brooklyn" answering.
        if candidates.len() < limit && tokens.len() >= 2 {
            for &doc in &tallies.touched {
                if usize::from(tallies.hit_count[doc]) == tokens.len() - 1
                    && !via_street_words.contains_key(&doc)
                {
                    candidates.push(doc);
                }
            }
        }

        let mut pool: Vec<Candidate> = Vec::new();
        let pool_size = limit * POOL_FACTOR * if corrected { FUZZY_POOL_FACTOR } else { 1 };
        for &doc in &candidates {
            let kind = self.kinds[doc];
            if wanted
                .as_ref()
                .is_some_and(|wanted| !wanted.contains(&kind))
            {
                continue;
            }
            let named = usize::from(tallies.hit_count[doc]);
            let linked = via_street_words.get(&doc).copied().unwrap_or(0);
            let points = f64::from(tallies.quality[doc]) / QUALITY_SCALE;
            let (token_count, _) = unpack_token_info(self.token_info[doc]);
            let meters = self.meters_from(doc, center);
            // An upper bound, since the rescore can only lower it, so the cut never drops a real answer.
            let place = self.place_factor(
                doc,
                meters,
                named_whole_area(
                    kind,
                    named as i64,
                    points,
                    true,
                    tokens.len(),
                    // The table counts the display name, shorter than a spelled-out street; err long.
                    token_count.max(named),
                ),
            );
            let candidate = Candidate {
                doc,
                quality: points,
                named,
                linked,
                meters,
                score: text_score(points, named as i64, linked, tokens.len(), token_count) * place,
            };
            let key = (candidate.doc, candidate.score);
            // Bounded insertion, not a heap: most candidates fail one comparison against the worst entry.
            if pool.len() < pool_size {
                pool.push(candidate);
            } else if pool_size > 0
                && self.better_than(key, (pool[pool_size - 1].doc, pool[pool_size - 1].score))
                    == std::cmp::Ordering::Less
            {
                pool[pool_size - 1] = candidate;
            } else {
                continue;
            }
            let mut at = pool.len() - 1;
            while at > 0
                && self.better_than(key, (pool[at - 1].doc, pool[at - 1].score))
                    == std::cmp::Ordering::Less
            {
                pool[at] = pool[at - 1];
                at -= 1;
            }
            pool[at] = candidate;
        }

        // The order bonuses need the decoded name, which is why they apply only to the pool.
        let typed: HashSet<&str> = tokens.iter().map(String::as_str).collect();
        let mut finalists: Vec<(usize, String, f64, f64)> = pool
            .iter()
            .map(|candidate| {
                let Candidate {
                    doc,
                    quality,
                    named,
                    linked,
                    meters,
                    ..
                } = *candidate;
                let name = self.doc_name(doc);
                let kind = self.kinds[doc];
                let mut best = (0.0, 0.0);
                for name_words in spellings_of(kind, &name, tokens.len()) {
                    let answered = named as i64 - doubled_words(&query_words, &name_words) as i64;
                    let leads = name_words
                        .first()
                        .is_some_and(|first| first.starts_with(tokens[0].as_str()));
                    let whole = !name_words.is_empty()
                        && name_words.iter().all(|word| typed.contains(word.as_str()));
                    let answered_quality = (quality * answered as f64) / named as f64;
                    let place = self.place_factor(
                        doc,
                        meters,
                        named_whole_area(
                            kind,
                            answered,
                            answered_quality,
                            leads,
                            tokens.len(),
                            name_words.len(),
                        ),
                    );
                    // A word that doubled up takes its share of quality with it: the accumulator holds one sum.
                    let text = text_score(
                        answered_quality,
                        answered,
                        linked,
                        tokens.len(),
                        name_words.len().min(MAX_NAME_TOKENS),
                    ) * if leads { FIRST_WORD_BONUS } else { 1.0 }
                        * if opens_name(&query_words, &name_words) {
                            OPENING_BONUS
                        } else {
                            1.0
                        }
                        * if whole { WHOLE_NAME_BONUS } else { 1.0 };
                    if text * place > best.1 {
                        best = (text, text * place);
                    }
                }
                (doc, name, best.0, best.1)
            })
            .collect();
        finalists.sort_by(|left, right| self.better_than((left.0, left.3), (right.0, right.3)));
        finalists.truncate(limit);

        finalists
            .into_iter()
            .map(|(doc, name, text, score)| {
                let (street_index, number) = self.doc_payload(doc);
                let at = self.doc_at(doc);
                SearchHit {
                    doc,
                    kind: self.kinds[doc],
                    name,
                    lat: at.lat,
                    lng: at.lng,
                    score,
                    text,
                    category: self.category_of(doc),
                    place_index: self.doc_place(doc),
                    street_index,
                    number,
                }
            })
            .collect()
    }

    fn category_of(&self, doc: usize) -> Option<String> {
        (self.category[doc] as usize)
            .checked_sub(1)
            .and_then(|category| self.categories.get(category))
            .cloned()
    }

    /// The door and borough under a document's name, as search labels it (`docLabel`).
    pub fn doc_label(&self, addresses: &AddressIndex, doc: usize) -> String {
        let (street_index, number) = self.doc_payload(doc);
        label_of(addresses, self.doc_place(doc), street_index, number)
    }
}

/// A ranked answer to a search, house numbers and names together (`CityHit`).
#[derive(Clone, Debug, PartialEq)]
pub struct PlaceHit {
    /// What the answer is; a house number is a street.
    pub kind: PlaceKind,
    /// The display name, or "205 East Houston Street" for a door.
    pub name: String,
    /// "205 E Houston St, Manhattan", or "" where nothing places it.
    pub label: String,
    /// Degrees north.
    pub lat: f64,
    /// Degrees east.
    pub lng: f64,
    /// The rank, higher first.
    pub score: f64,
    /// The Overture slug, or the routes a station serves.
    pub category: Option<String>,
    /// Whether the house number found is the one asked; `None` when no number was asked.
    pub exact: Option<bool>,
}

// The door and borough under a result's name; a place with no address still gets its borough.
fn label_of(
    addresses: &AddressIndex,
    place: Option<usize>,
    street_index: Option<usize>,
    number: Option<HouseNumber>,
) -> String {
    let mut parts = Vec::new();
    if let (Some(street), Some(number)) = (street_index, number) {
        parts.push(format!(
            "{} {}",
            number.format(),
            addresses.street_display_name(street)
        ));
    }
    if let Some(place) = addresses.place(place) {
        parts.push(place.to_owned());
    }
    parts.join(", ")
}

/// A place name ending the query ("312 Court St Brooklyn") and the rest; the longest wins.
pub(crate) fn split_trailing_place(places: &[String], text: &str) -> Option<(String, usize)> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut best: Option<(String, usize, usize)> = None;
    for (place, name) in places.iter().enumerate() {
        let name_length = js_length(name);
        // Measured on the original text: Turkish İ lowercases to two code points.
        let Some(at) = units.len().checked_sub(name_length).filter(|&at| at > 0) else {
            continue;
        };
        // On a word boundary, or "Court St Islander" would match "Island".
        if String::from_utf16_lossy(&units[at..]).to_lowercase() != name.to_lowercase()
            || !is_js_space_unit(units[at - 1]) && units[at - 1] != u16::from(b',')
        {
            continue;
        }
        let mut end = at;
        while end > 0 && (is_js_space_unit(units[end - 1]) || units[end - 1] == u16::from(b',')) {
            end -= 1;
        }
        // What remains must still name something, or "Brooklyn" alone would answer from a borough center.
        if end >= MIN_QUERY_CHARS && best.as_ref().is_none_or(|best| name_length > best.2) {
            best = Some((String::from_utf16_lossy(&units[..end]), place, name_length));
        }
    }
    best.map(|(text, place, _)| (text, place))
}

fn names_whole_street(asked: &[String], street: &str) -> bool {
    tokenize(street)
        .iter()
        .all(|word| asked.iter().any(|token| word.starts_with(token.as_str())))
}

/// A region's two search files, decoded: names and doors.
pub struct PlaceIndex {
    pub(crate) names: SearchIndex,
    pub(crate) addresses: AddressIndex,
}

impl PlaceIndex {
    /// Decodes `search/<region>.bin.gz` and `addresses/<region>.bin.gz`, both gzipped.
    pub fn decode(search_gz: &[u8], addresses_gz: &[u8]) -> Result<Self, DecodeError> {
        Ok(Self {
            names: SearchIndex::decode(crate::gunzip(search_gz)?)?,
            addresses: AddressIndex::decode(crate::gunzip(addresses_gz)?)?,
        })
    }

    /// Builds from the ungzipped files.
    #[cfg(test)]
    pub(crate) fn from_files(search: Vec<u8>, addresses: Vec<u8>) -> Result<Self, DecodeError> {
        Ok(Self {
            names: SearchIndex::decode(search)?,
            addresses: AddressIndex::decode(addresses)?,
        })
    }

    // Answered with the number the file has, never the typed one; a number past a street's ends isn't.
    fn address_answers(&self, query: &AddressQuery, center: LatLng, limit: usize) -> Vec<PlaceHit> {
        let AddressQuery { number, street } = query;
        let named = split_trailing_place(&self.addresses.places, street);
        let text = named
            .as_ref()
            .map_or(street.as_str(), |(text, _)| text.as_str());
        if js_length(text) < MIN_QUERY_CHARS {
            return Vec::new();
        }
        let from = named
            .as_ref()
            .and_then(|&(_, place)| self.names.place_centers[place])
            .unwrap_or(center);
        let streets = self.names.search_names(&SearchRequest {
            text,
            center: from,
            limit: MAX_SCANNED_STREETS,
            kinds: Some(&[PlaceKind::Street]),
        });
        let asked = tokenize(text);
        let mut hits = Vec::new();
        for found in streets {
            // No ADDR run means no number lookup, and a borough the reader named is a requirement.
            let Some(street_index) = found.street_index else {
                continue;
            };
            if named
                .as_ref()
                .is_some_and(|&(_, place)| found.place_index != Some(place))
            {
                continue;
            }
            let door = find_number(&self.addresses.street_addresses(street_index), number);
            // Guess a nearby number only for a fully named street: "5 Av" prefix-matches every avenue.
            let whole_street = names_whole_street(&asked, &found.name);
            let Some((address, exact)) = door.filter(|&(_, exact)| exact || whole_street) else {
                continue;
            };
            hits.push(PlaceHit {
                kind: PlaceKind::Street,
                name: format!("{} {}", address.number.format(), found.name),
                label: self
                    .addresses
                    .place(found.place_index)
                    .unwrap_or_default()
                    .to_owned(),
                lat: address.lat,
                lng: address.lng,
                score: found.text
                    * prominence_factor(if exact && whole_street {
                        EXACT_ADDRESS_PROMINENCE
                    } else {
                        NEAREST_ADDRESS_PROMINENCE
                    })
                    * named_distance_factor(meters_between(
                        LatLng {
                            lat: address.lat,
                            lng: address.lng,
                        },
                        from,
                    )),
                category: None,
                exact: Some(exact),
            });
            if hits.len() >= limit {
                break;
            }
        }
        hits
    }

    // Run as typed and again without a trailing borough, measured from it; scores decide which was meant.
    fn name_answers(&self, text: &str, center: LatLng, limit: usize) -> Vec<SearchHit> {
        let direct = self.names.search_names(&SearchRequest {
            text,
            center,
            limit,
            kinds: None,
        });
        let Some((rest, place)) = split_trailing_place(&self.addresses.places, text) else {
            return direct;
        };
        let nearby = self.names.search_names(&SearchRequest {
            text: &rest,
            center: self.names.place_centers[place].unwrap_or(center),
            limit,
            kinds: None,
        });
        let mut best: Vec<SearchHit> = Vec::new();
        let mut position: HashMap<usize, usize> = HashMap::new();
        for hit in direct.into_iter().chain(nearby) {
            match position.get(&hit.doc) {
                Some(&at) => {
                    if hit.score > best[at].score {
                        best[at] = hit;
                    }
                }
                None => {
                    position.insert(hit.doc, best.len());
                    best.push(hit);
                }
            }
        }
        best.sort_by(|left, right| {
            compare_scores(left.score, right.score).unwrap_or(std::cmp::Ordering::Equal)
        });
        best.truncate(limit);
        best
    }

    /// The ranked hits for a query near a center, house numbers and names ranked by one score
    /// (`searchCity`).
    pub fn query(&self, text: &str, center: LatLng, limit: usize) -> Vec<PlaceHit> {
        let doors = parse_address_query(text)
            .map(|parsed| self.address_answers(&parsed, center, limit))
            .unwrap_or_default();
        // Names run even after an address parse: "5 Guys" is a name, and scores tell the two apart.
        let named = self
            .name_answers(text, center, limit)
            .into_iter()
            .map(|hit| PlaceHit {
                label: label_of(
                    &self.addresses,
                    hit.place_index,
                    hit.street_index,
                    hit.number,
                ),
                kind: hit.kind,
                name: hit.name,
                lat: hit.lat,
                lng: hit.lng,
                score: hit.score,
                category: hit.category,
                exact: None,
            });
        let mut hits: Vec<PlaceHit> = doors.into_iter().chain(named).collect();
        hits.sort_by(|left, right| {
            compare_scores(left.score, right.score).unwrap_or(std::cmp::Ordering::Equal)
        });
        hits.truncate(limit);
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::place_test_files::{
        AddressRow, HERE, SearchDoc, build, encode_addresses, place, plain_number, random,
        street_tokens,
    };

    fn search(index: &SearchIndex, text: &str, limit: usize) -> Vec<SearchHit> {
        index.search_names(&SearchRequest {
            text,
            center: HERE,
            limit,
            kinds: None,
        })
    }

    fn names_within(index: &SearchIndex, text: &str, limit: usize) -> Vec<String> {
        search(index, text, limit)
            .into_iter()
            .map(|hit| hit.name)
            .collect()
    }

    fn names(index: &SearchIndex, text: &str) -> Vec<String> {
        names_within(index, text, 20)
    }

    fn at(doc: SearchDoc, lat: f64, lng: f64) -> SearchDoc {
        SearchDoc { lat, lng, ..doc }
    }

    fn prominent(doc: SearchDoc, prominence: u8) -> SearchDoc {
        SearchDoc { prominence, ..doc }
    }

    fn street(name: &str, street_index: usize) -> SearchDoc {
        SearchDoc {
            kind: PlaceKind::Street,
            street_index: Some(street_index),
            prominence: 110,
            ..place(name)
        }
    }

    fn on_street(doc: SearchDoc, street_index: usize) -> SearchDoc {
        SearchDoc {
            street_index: Some(street_index),
            ..doc
        }
    }

    fn numbered_street(pretty: &str, source: &str, street_index: usize) -> SearchDoc {
        SearchDoc {
            tokens: street_tokens(source, pretty),
            ..street(pretty, street_index)
        }
    }

    const WORDS: [&str; 24] = [
        "joes",
        "pizza",
        "pizzeria",
        "cafe",
        "coffee",
        "bakery",
        "park",
        "playground",
        "bridge",
        "broadway",
        "court",
        "carmine",
        "bryant",
        "williamsburg",
        "atlantic",
        "avenue",
        "street",
        "corner",
        "corp",
        "company",
        "cosmetics",
        "grand",
        "central",
        "terminal",
    ];

    #[test]
    fn every_word_of_every_name_finds_its_own_document_whole_or_as_a_prefix() {
        let mut next = random(20_260_824);
        let docs: Vec<SearchDoc> = (0..120)
            .map(|_| {
                let count = 1 + (next() * 4.0) as usize;
                let words: Vec<&str> = (0..count)
                    .map(|_| WORDS[(next() * WORDS.len() as f64) as usize])
                    .collect();
                let doc = place(&words.join(" "));
                let lat = HERE.lat + (next() - 0.5) * 0.2;
                let lng = HERE.lng + (next() - 0.5) * 0.2;
                prominent(at(doc, lat, lng), (next() * 256.0) as u8)
            })
            .collect();
        let index = build(&docs);
        // Wide enough that nothing is cut: the claim is findability, not ordering.
        let limit = docs.len() * 2;
        for doc in &docs {
            for word in &doc.tokens {
                assert!(names_within(&index, word, limit).contains(&doc.name));
                for length in 2..word.len() {
                    assert!(names_within(&index, &word[..length], limit).contains(&doc.name));
                }
            }
            assert!(names_within(&index, &doc.name, limit).contains(&doc.name));
        }
    }

    #[test]
    fn a_prefix_run_spanning_several_front_coded_blocks_comes_back_whole() {
        // Forty-one tokens: the run starts inside one block, crosses two boundaries and stops in another.
        let mut docs: Vec<SearchDoc> = (0..41).map(|at| place(&format!("alpha{at:03}"))).collect();
        docs.extend([place("beta"), place("zulu")]);
        let index = build(&docs);
        assert_eq!(names_within(&index, "alpha", 100).len(), 41);
        assert_eq!(names_within(&index, "alpha007", 100)[0], "alpha007");
    }

    #[test]
    fn binary_search_reaches_a_token_in_the_last_block() {
        let docs: Vec<SearchDoc> = (0..200).map(|at| place(&format!("token{at:03}"))).collect();
        let index = build(&docs);
        assert_eq!(names_within(&index, "token199", 10)[0], "token199");
        assert_eq!(names_within(&index, "token000", 10)[0], "token000");
    }

    #[test]
    fn a_token_on_hundreds_of_documents_decodes_as_one_ascending_posting_list() {
        let docs: Vec<SearchDoc> = (0..300)
            .map(|at| place(&format!("common thing{at:03}")))
            .collect();
        let index = build(&docs);
        let found: HashSet<String> = names_within(&index, "common", 400).into_iter().collect();
        assert_eq!(found.len(), 300);
    }

    #[test]
    fn two_words_find_a_document_in_either_order_and_one_that_matches_nothing_does_not() {
        let index = build(&[
            place("Joes Pizza"),
            place("Pizza Palace"),
            place("Joes Bakery"),
        ]);
        assert_eq!(names(&index, "joes pizza")[0], "Joes Pizza");
        assert_eq!(names(&index, "pizza joes")[0], "Joes Pizza");
        assert_eq!(names(&index, "joes pizza broadway")[0], "Joes Pizza");
    }

    #[test]
    fn a_word_the_name_does_not_contain_still_answers_below_anything_that_matched_them_all() {
        let index = build(&[place("Joes Pizza"), place("Pizza Corner Cafe")]);
        let hits = search(&index, "pizza corner", 20);
        assert_eq!(hits[0].name, "Pizza Corner Cafe");
        assert!(hits.iter().any(|hit| hit.name == "Joes Pizza"));
        assert!(hits[0].score > hits[1].score);
    }

    #[test]
    fn two_words_of_a_query_cannot_both_be_answered_by_one_word_of_a_name() {
        // Both words reach the one word "Shake", which must not count as answering the whole query.
        let index = build(&[
            place("Shake Top DeLite"),
            at(place("Shake Shack"), HERE.lat + 0.02, HERE.lng),
        ]);
        assert_eq!(names(&index, "shake sh")[0], "Shake Shack");
        assert!(names(&index, "shake sh").contains(&"Shake Top DeLite".to_owned()));
        assert_eq!(names(&index, "shake")[0], "Shake Top DeLite");
    }

    #[test]
    fn a_word_may_take_a_name_word_from_an_earlier_one_that_has_another() {
        // The first word could take "Shake" and starve the second; the pairing must be the best one.
        let index = build(&[place("Shake Shack")]);
        let hits = search(&index, "sh shake", 5);
        let whole = search(&index, "shake shack", 5);
        assert!(hits[0].score > 0.5 * whole[0].score);
    }

    #[test]
    fn the_shorter_name_wins_on_the_same_words() {
        let index = build(&[place("Joes Pizza and Pasta Palace"), place("Joes Pizza")]);
        assert_eq!(names(&index, "joes pizza")[0], "Joes Pizza");
    }

    #[test]
    fn a_name_the_query_opens_leads_one_that_only_contains_it_other_things_equal() {
        let index = build(&[
            place("Above Peter Luger"),
            place("Peter Luger Steak House"),
            place("Peter Lugers of Brooklyn"),
        ]);
        for text in ["Peter Luger", "peter lug", "peter lugar"] {
            assert_eq!(names(&index, text)[2], "Above Peter Luger", "{text}");
        }
        // Every word but the last was finished, so a longer word is not what was typed.
        let barry = build(&[place("Ray Barry Gift"), place("Barryville Gift Shop")]);
        assert_eq!(names(&barry, "barry gi")[0], "Ray Barry Gift");
    }

    #[test]
    fn a_name_the_query_opens_does_not_bury_one_far_nearer_or_far_better_known() {
        let steakhouse = || place("Peter Luger Steak House");
        let nearer = build(&[
            place("Above Peter Luger"),
            at(steakhouse(), HERE.lat + 0.01, HERE.lng),
        ]);
        assert_eq!(names(&nearer, "peter luger")[0], "Above Peter Luger");
        let known = build(&[prominent(place("Above Peter Luger"), 220), steakhouse()]);
        assert_eq!(names(&known, "peter luger")[0], "Above Peter Luger");
    }

    #[test]
    fn a_prefix_scores_by_how_much_of_the_word_it_is() {
        let index = build(&[place("Pizzeria Uno"), place("Pizza")]);
        assert_eq!(names(&index, "pizz"), ["Pizza", "Pizzeria Uno"]);
    }

    #[test]
    fn distance_outranks_prominence_and_prominence_breaks_an_equal_match() {
        let index = build(&[
            prominent(at(place("Starbucks"), HERE.lat + 0.05, HERE.lng), 240),
            place("Starbucks"),
        ]);
        assert_eq!(search(&index, "starbucks", 5)[0].lat, HERE.lat);

        let tie = build(&[
            prominent(place("Chambers Street"), 240),
            prominent(place("Chambers Street"), 80),
        ]);
        let ordered = search(&tie, "chambers street", 5);
        assert!(ordered[0].score > ordered[1].score);
    }

    #[test]
    fn the_two_ranking_factors_are_monotone_over_their_whole_range() {
        assert!((prominence_factor(0.0) - 0.3).abs() < 1e-6);
        assert!((prominence_factor(255.0) - 1.0).abs() < 1e-6);
        assert!(prominence_factor(240.0) > prominence_factor(120.0));
        assert!((distance_factor(0.0) - 1.0).abs() < 1e-6);
        assert!(distance_factor(0.0) > distance_factor(500.0));
        assert!(distance_factor(500.0) > distance_factor(5000.0));
        assert!((distance_factor(1e6) - 0.25).abs() < 1e-6);
    }

    #[test]
    fn a_name_is_found_the_way_it_would_be_typed_rather_than_the_way_it_is_spelled() {
        let index = build(&[place("Café Grumpy"), place("Joe's Coffee")]);
        assert!(names(&index, "cafe").contains(&"Café Grumpy".to_owned()));
        assert!(names(&index, "joes").contains(&"Joe's Coffee".to_owned()));
        assert_eq!(names(&index, "grumpy")[0], "Café Grumpy");
    }

    #[test]
    fn one_character_answers_nothing() {
        let index = build(&[place("Pizza")]);
        assert!(names(&index, "p").is_empty());
        assert!(names(&index, " ").is_empty());
    }

    #[test]
    fn the_address_a_place_sits_at_survives_the_round_trip() {
        let index = build(&[
            SearchDoc {
                street_index: Some(4211),
                number: Some(plain_number(7)),
                place_index: Some(0),
                ..place("Joes Pizza")
            },
            SearchDoc {
                street_index: Some(12),
                number: Some(HouseNumber {
                    major: 126,
                    minor: 10,
                    suffix: 2,
                }),
                place_index: Some(3),
                ..place("Bridge Cafe")
            },
            SearchDoc {
                kind: PlaceKind::Street,
                street_index: Some(9),
                ..place("Prospect Park")
            },
        ]);
        let pizza = &search(&index, "joes pizza", 1)[0];
        assert_eq!(pizza.street_index, Some(4211));
        assert_eq!(pizza.number, Some(plain_number(7)));
        assert_eq!(pizza.place_index, Some(0));

        let bridge = &search(&index, "bridge cafe", 1)[0];
        assert_eq!(
            bridge.number,
            Some(HouseNumber {
                major: 126,
                minor: 10,
                suffix: 2
            })
        );
        assert_eq!(bridge.place_index, Some(3));

        let park = &search(&index, "prospect", 1)[0];
        assert_eq!(park.kind, PlaceKind::Street);
        assert_eq!(park.street_index, Some(9));
        assert_eq!(park.number, None);
        assert_eq!(park.place_index, None);
    }

    #[test]
    fn a_category_comes_back_as_the_slug_it_was_baked_from() {
        let index = build(&[
            SearchDoc {
                category: Some("pizza_restaurant".to_owned()),
                ..place("Joes Pizza")
            },
            SearchDoc {
                category: Some("park".to_owned()),
                ..place("Washington Square Park")
            },
            SearchDoc {
                kind: PlaceKind::Street,
                ..place("Bow Bridge")
            },
        ]);
        assert_eq!(search(&index, "bow", 5)[0].category, None);
        assert_eq!(
            search(&index, "joes", 5)[0].category.as_deref(),
            Some("pizza_restaurant")
        );
    }

    #[test]
    fn coordinates_come_back_where_the_documents_were_whatever_order_they_were_written_in() {
        let docs: Vec<SearchDoc> = (0..60)
            .map(|at_index| {
                at(
                    place(&format!("spot{at_index:02}")),
                    40.5 + at_index as f64 * 0.007,
                    -74.2 + ((at_index * 37) % 60) as f64 * 0.008,
                )
            })
            .collect();
        let index = build(&docs);
        for doc in &docs {
            let hit = &search(&index, &doc.name, 1)[0];
            assert!((hit.lat - doc.lat).abs() < 5e-5);
            assert!((hit.lng - doc.lng).abs() < 5e-5);
        }
    }

    #[test]
    fn a_place_is_found_by_its_name_and_the_street_it_is_on_which_its_name_never_says() {
        let index = build(&[
            SearchDoc {
                street_index: Some(7),
                number: Some(plain_number(205)),
                ..place("Katz's Delicatessen")
            },
            on_street(place("Houston Street Cleaners"), 12),
            street("E Houston St", 7),
            street("Grand St", 12),
        ]);
        assert_eq!(
            names(&index, "Katz's Delicatessen E Houston St"),
            ["Katz's Delicatessen"]
        );
        // The deli is not on Grand Street.
        assert!(names(&index, "Katz's Delicatessen Grand St").is_empty());
    }

    #[test]
    fn the_street_link_needs_the_street_not_merely_the_words_the_street_is_made_of() {
        let index = build(&[
            on_street(place("Joes Pizza"), 3),
            street("Carmine St", 3),
            street("Bleecker St", 4),
        ]);
        assert_eq!(names(&index, "joes pizza carmine st"), ["Joes Pizza"]);
        assert!(names(&index, "joes pizza bleecker st").is_empty());
    }

    #[test]
    fn a_street_that_answers_the_whole_query_is_not_buried_under_the_shops_on_it() {
        let index = build(&[
            on_street(place("Bedford Hall"), 3),
            on_street(place("Bedford Galleries"), 3),
            street("Bedford Avenue", 3),
        ]);
        // Every shop on Bedford Avenue can borrow "av" from it, which must not bury the street itself.
        assert_eq!(names(&index, "bedford av")[0], "Bedford Avenue");
    }

    #[test]
    fn a_street_the_query_names_in_full_leads_the_places_that_only_carry_its_words() {
        let index = build(&[
            prominent(place("Court Street Post Office"), 200),
            prominent(place("Kings County Court House"), 200),
            street("Court Street", 3),
            street("Stable Court", 4),
        ]);
        // Stable Court has the same two words, but what was typed must start where the name does.
        assert_eq!(
            names(&index, "court st"),
            [
                "Court Street",
                "Court Street Post Office",
                "Stable Court",
                "Kings County Court House"
            ]
        );
    }

    #[test]
    fn the_avenue_the_query_spells_in_full_beats_the_one_it_only_opens() {
        let index = build(&[
            numbered_street("5th Avenue", "5 AVE", 3),
            numbered_street("57th Avenue", "57 AVE", 4),
        ]);
        // "5" is a word of 5 AVE but only the first character of 57 AVE.
        assert_eq!(names(&index, "5 av"), ["5th Avenue", "57th Avenue"]);
    }

    #[test]
    fn a_name_spells_out_the_numbers_in_it_and_only_a_name_that_has_one() {
        let words = |text: &str| -> Vec<String> { text.split(' ').map(str::to_owned).collect() };
        assert_eq!(
            spelled_ordinals(&words("5th avenue")),
            Some(words("fifth avenue"))
        );
        assert_eq!(spelled_ordinals(&words("5 ave")), Some(words("fifth ave")));
        assert_eq!(
            spelled_ordinals(&words("west 21st street")),
            Some(words("west twenty first street"))
        );
        assert_eq!(spelled_ordinals(&words("court street")), None);
        assert_eq!(spelled_ordinals(&words("10000 street")), None);
    }

    #[test]
    fn the_place_a_query_ends_in_is_cut_at_an_offset_into_the_query_itself() {
        let brooklyn = ["Brooklyn".to_owned()];
        assert_eq!(
            split_trailing_place(&brooklyn, "312 Court St Brooklyn"),
            Some(("312 Court St".to_owned(), 0))
        );
        // Turkish İ lowercases to two code points.
        assert_eq!(
            split_trailing_place(&brooklyn, "İstiklal Caddesi Brooklyn"),
            Some(("İstiklal Caddesi".to_owned(), 0))
        );
    }

    #[test]
    fn a_door_on_a_street_the_query_only_opened_is_not_the_top_of_the_scale() {
        // The doorway is underfoot and the avenue is three kilometers north.
        let fifth = LatLng {
            lat: HERE.lat + 0.027,
            lng: HERE.lng,
        };
        let address_bytes = encode_addresses(&[
            AddressRow {
                street: "5 AVE",
                place: "",
                number: plain_number(5),
                lat: fifth.lat,
                lng: fifth.lng,
            },
            AddressRow {
                street: "AVENUE A",
                place: "",
                number: plain_number(5),
                lat: HERE.lat,
                lng: HERE.lng,
            },
        ]);
        let addresses = AddressIndex::decode(address_bytes.clone()).expect("addresses");
        let ordinal_of = |name: &str| -> usize {
            (0..addresses.street_count())
                .find(|&street| addresses.street_display_name(street) == name)
                .expect("a street")
        };
        let names = crate::place_test_files::encode_search(&[
            at(
                numbered_street("5th Avenue", "5 AVE", ordinal_of("5th Avenue")),
                fifth.lat,
                fifth.lng,
            ),
            numbered_street("Avenue A", "AVENUE A", ordinal_of("Avenue A")),
        ]);
        let region = PlaceIndex::from_files(names, address_bytes).expect("region");
        let answers = |text: &str| -> Vec<String> {
            region
                .query(text, HERE, 5)
                .into_iter()
                .map(|hit| hit.name)
                .collect()
        };
        assert_eq!(answers("5 Av")[0], "5th Avenue");
        assert_eq!(answers("5 Avenue A")[0], "5 Avenue A");
    }

    #[test]
    fn a_neighborhood_the_query_names_is_not_the_school_named_after_it() {
        let index = build(&[
            prominent(place("Williamsburg Montessori School"), 150),
            SearchDoc {
                kind: PlaceKind::Neighborhood,
                ..prominent(at(place("Williamsburg"), HERE.lat + 0.027, HERE.lng), 150)
            },
        ]);
        // The district is 3 km off and the school underfoot, since a district is filed at its middle.
        assert_eq!(names(&index, "williamsburg")[0], "Williamsburg");
    }

    #[test]
    fn a_name_that_answered_on_its_own_outranks_one_that_needed_its_street() {
        let index = build(&[
            on_street(place("Carmine Pizza"), 9),
            on_street(place("Joes Pizza"), 3),
            street("Carmine St", 3),
            street("Bleecker St", 9),
        ]);
        assert_eq!(names(&index, "carmine pizza")[0], "Carmine Pizza");
    }

    #[test]
    fn the_kinds_a_caller_asks_for_are_the_only_ones_answered_and_every_kind_still_matches() {
        let index = build(&[on_street(place("Joes Pizza"), 3), street("Carmine St", 3)]);
        assert_eq!(names(&index, "carmine"), ["Carmine St"]);
        let only_places = |text: &str| -> Vec<String> {
            index
                .search_names(&SearchRequest {
                    text,
                    center: HERE,
                    limit: 5,
                    kinds: Some(&[PlaceKind::Place]),
                })
                .into_iter()
                .map(|hit| hit.name)
                .collect()
        };
        assert!(only_places("carmine").is_empty());
        // Still matched, since it answers the place on it.
        assert_eq!(only_places("joes pizza carmine"), ["Joes Pizza"]);
    }

    const BROOKLYN: LatLng = LatLng {
        lat: 40.688,
        lng: -73.993,
    };
    const MANHATTAN: LatLng = LatLng {
        lat: 40.748,
        lng: -73.985,
    };

    fn boroughs(docs: &[SearchDoc]) -> PlaceIndex {
        let addresses = encode_addresses(&[
            AddressRow {
                street: "COURT ST",
                place: "Brooklyn",
                number: plain_number(312),
                lat: 40.688,
                lng: -73.993,
            },
            AddressRow {
                street: "5 AVE",
                place: "Manhattan",
                number: plain_number(350),
                lat: 40.748,
                lng: -73.985,
            },
        ]);
        PlaceIndex::from_files(crate::place_test_files::encode_search(docs), addresses)
            .expect("region")
    }

    fn in_place(doc: SearchDoc, at_point: LatLng, place_index: usize) -> SearchDoc {
        SearchDoc {
            place_index: Some(place_index),
            ..at(doc, at_point.lat, at_point.lng)
        }
    }

    #[test]
    fn a_borough_named_at_the_end_of_a_query_is_where_the_answer_is_measured_from() {
        let region = boroughs(&[
            in_place(place("Joes Pizza"), BROOKLYN, 0),
            in_place(place("Joes Pizza"), MANHATTAN, 1),
        ]);
        let named = |text: &str| region.query(text, MANHATTAN, 5)[0].lat;
        // No pizzeria is called "Brooklyn", so the word says which of the two was meant.
        assert!((named("joes pizza brooklyn") - BROOKLYN.lat).abs() < 5e-4);
        assert!((named("joes pizza") - MANHATTAN.lat).abs() < 5e-4);
    }

    #[test]
    fn a_query_that_only_names_a_borough_keeps_its_words() {
        let region = boroughs(&[
            in_place(place("Brooklyn Bagel"), MANHATTAN, 1),
            in_place(place("Bagel Shop"), BROOKLYN, 0),
        ]);
        // The whole text is searched too, so a name carrying the borough wins over stripping it.
        assert_eq!(
            region.query("brooklyn bagel", MANHATTAN, 5)[0].name,
            "Brooklyn Bagel"
        );
    }

    #[test]
    fn a_station_is_answered_with_the_routes_it_serves_out_of_the_category_slot() {
        let region = boroughs(&[SearchDoc {
            kind: PlaceKind::Station,
            category: Some("4/5/6/L/N/Q/R/W".to_owned()),
            prominence: 240,
            ..place("14 St-Union Sq")
        }]);
        let hit = &region.query("union sq", HERE, 5)[0];
        assert_eq!(hit.kind, PlaceKind::Station);
        assert_eq!(hit.category.as_deref(), Some("4/5/6/L/N/Q/R/W"));
        assert_eq!(hit.exact, None);
    }

    #[test]
    fn a_word_spelled_wrong_finds_the_name_under_the_one_spelled_right() {
        let index = build(&[
            place("Katzs Delicatessen"),
            place("Kanz Express Delicatessen"),
        ]);
        // Two edits in eleven letters, which the walk allows a word this long.
        assert_eq!(
            names(&index, "katzs delicatesen"),
            ["Katzs Delicatessen", "Kanz Express Delicatessen"]
        );
        // A match one edit away is worth a little over half of the same match spelled right.
        assert_eq!(names(&index, "katzs delicatessen")[0], "Katzs Delicatessen");
    }

    #[test]
    fn a_word_of_three_letters_is_never_corrected_a_word_of_four_is() {
        let index = build(&[place("Bath House"), place("Path House")]);
        assert_eq!(names(&index, "bath"), ["Bath House", "Path House"]);
        assert_eq!(names(&index, "bat"), ["Bath House"]);
    }

    #[test]
    fn a_query_that_is_already_answered_plentifully_is_not_corrected() {
        // The fuzzy pass costs a dictionary walk, so it is skipped when enough results match outright.
        let mut docs: Vec<SearchDoc> = (0..25)
            .map(|at_index| place(&format!("Pizza Place {at_index:02}")))
            .collect();
        // Prominent enough to lead if matched at all, so its absence means the pass never ran.
        docs.push(prominent(place("Pizzo Place"), 255));
        let index = build(&docs);
        assert!(!names(&index, "pizza place").contains(&"Pizzo Place".to_owned()));
        assert!(names(&index, "pizza place 07").contains(&"Pizzo Place".to_owned()));
    }

    #[test]
    fn a_street_spelled_out_in_words_is_the_one_whose_every_word_was_spelled() {
        // The fully named street is 3 km off and the half-named one underfoot; only the words can win.
        let index = build(&[
            at(
                numbered_street("5th Avenue", "5 AVE", 3),
                HERE.lat + 0.027,
                HERE.lng,
            ),
            numbered_street("55th Avenue", "55 AVE", 4),
        ]);
        // 55 AVE carries `fifth` too; only the spelled-out reading shows it is two thirds named.
        assert_eq!(names(&index, "fifth avenue"), ["5th Avenue", "55th Avenue"]);
        assert_eq!(names(&index, "fifth ave"), ["5th Avenue", "55th Avenue"]);
        assert_eq!(names(&index, "fifty fifth avenue")[0], "55th Avenue");
    }
}
