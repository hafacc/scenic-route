//! SRCH and ADDR files written the way web/scripts/search-index.ts and addresses.ts write them, so
//! the place-search tests build the same small indexes the web's tests do.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::js::js_round;
use crate::place_addresses::AddressIndex;
use crate::place_format::{
    COORD_SCALE, DICT_BLOCK, HAS_NUMBER, HAS_STREET, HouseNumber, MAX_NAME_TOKENS, MAX_PLACES,
    PlaceKind, RESTART_BYTES, ordinal_value, ordinal_words, tokenize,
};
use crate::place_index::{PlaceIndex, SearchIndex};
use crate::snap::LatLng;

/// The test documents' center, as the web's tests place them.
pub(crate) const HERE: LatLng = LatLng {
    lat: 40.73,
    lng: -73.99,
};

/// One document for [`encode_search`].
#[derive(Clone, Debug)]
pub(crate) struct SearchDoc {
    pub name: String,
    pub kind: PlaceKind,
    pub tokens: Vec<String>,
    pub lat: f64,
    pub lng: f64,
    pub prominence: u8,
    pub category: Option<String>,
    pub place_index: Option<usize>,
    pub street_index: Option<usize>,
    pub number: Option<HouseNumber>,
}

fn distinct(words: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for word in words {
        if !kept.contains(&word) {
            kept.push(word);
        }
    }
    kept
}

/// A place at [`HERE`] with the web tests' default prominence and its name's distinct words.
pub(crate) fn place(name: &str) -> SearchDoc {
    SearchDoc {
        name: name.to_owned(),
        kind: PlaceKind::Place,
        tokens: distinct(tokenize(name)),
        lat: HERE.lat,
        lng: HERE.lng,
        prominence: 120,
        category: None,
        place_index: None,
        street_index: None,
        number: None,
    }
}

/// Plain LEB128.
pub(crate) fn write_varint(bytes: &mut Vec<u8>, value: u64) {
    let mut rest = value;
    while rest >= 0x80 {
        bytes.push((rest % 128) as u8 + 0x80);
        rest /= 128;
    }
    bytes.push(rest as u8);
}

/// Signed to unsigned, small magnitudes small.
pub(crate) fn zigzag(value: i64) -> u64 {
    if value < 0 {
        (-2 * value - 1) as u64
    } else {
        (2 * value) as u64
    }
}

const HILBERT_SIZE: i64 = 1 << 16;

fn hilbert_index(cell_x: i64, cell_y: i64) -> i64 {
    let (mut column, mut row) = (cell_x, cell_y);
    let mut distance = 0;
    let mut step = HILBERT_SIZE / 2;
    while step >= 1 {
        let right = i64::from(column & step > 0);
        let up = i64::from(row & step > 0);
        distance += step * step * ((3 * right) ^ up);
        if up == 0 {
            if right == 1 {
                column = step - 1 - column;
                row = step - 1 - row;
            }
            std::mem::swap(&mut column, &mut row);
        }
        step /= 2;
    }
    distance
}

/// The SRCH bytes for `docs`.
pub(crate) fn encode_search(docs: &[SearchDoc]) -> Vec<u8> {
    let (mut south, mut west) = (f64::INFINITY, f64::INFINITY);
    let (mut north, mut east) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for doc in docs {
        south = south.min(doc.lat);
        north = north.max(doc.lat);
        west = west.min(doc.lng);
        east = east.max(doc.lng);
    }
    let lat_span = (north - south).max(1e-9);
    let lng_span = (east - west).max(1e-9);
    let cell = (HILBERT_SIZE - 1) as f64;
    let mut ordered: Vec<(&SearchDoc, i64, i64, i64)> = docs
        .iter()
        .map(|doc| {
            let column = js_round(((doc.lng - west) / lng_span) * cell) as i64;
            let row = js_round(((doc.lat - south) / lat_span) * cell) as i64;
            (
                doc,
                js_round(doc.lat * COORD_SCALE) as i64,
                js_round(doc.lng * COORD_SCALE) as i64,
                hilbert_index(column, row),
            )
        })
        .collect();
    ordered.sort_by_key(|&(.., order)| order);

    let categories: Vec<&str> = ordered
        .iter()
        .filter_map(|(doc, ..)| doc.category.as_deref())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let category_index: HashMap<&str, usize> = categories
        .iter()
        .enumerate()
        .map(|(index, category)| (*category, index))
        .collect();

    let mut postings: BTreeMap<Vec<u8>, Vec<u64>> = BTreeMap::new();
    for (id, (doc, ..)) in ordered.iter().enumerate() {
        for token in &doc.tokens {
            postings
                .entry(token.as_bytes().to_vec())
                .or_default()
                .push(id as u64);
        }
    }

    let mut bytes = b"SRCH".to_vec();
    bytes.push(2);
    let category_blob = categories.join("\n");
    write_varint(&mut bytes, category_blob.len() as u64);
    bytes.extend_from_slice(category_blob.as_bytes());
    write_varint(&mut bytes, ordered.len() as u64);
    let (mut previous_lat, mut previous_lng) = (0, 0);
    for &(doc, lat_units, lng_units, _) in &ordered {
        write_varint(&mut bytes, doc.name.len() as u64);
        bytes.extend_from_slice(doc.name.as_bytes());
        let kind = PlaceKind::ALL
            .iter()
            .position(|kind| *kind == doc.kind)
            .expect("a kind") as u8;
        let street = if doc.street_index.is_some() {
            HAS_STREET
        } else {
            0
        };
        let number = if doc.number.is_some() { HAS_NUMBER } else { 0 };
        bytes.push(kind | street | number);
        let place = doc.place_index.map_or(0, |place| {
            assert!(
                place < MAX_PLACES,
                "place {place} is past what a doc can name"
            );
            place + 1
        });
        let token_info = tokenize(&doc.name).len().min(MAX_NAME_TOKENS) * 256 + place;
        bytes.push((token_info >> 8) as u8);
        bytes.push((token_info & 0xff) as u8);
        bytes.push(doc.prominence);
        let category = doc
            .category
            .as_deref()
            .map_or(0, |category| category_index[category] as u64 + 1);
        write_varint(&mut bytes, category);
        write_varint(&mut bytes, zigzag(lat_units - previous_lat));
        write_varint(&mut bytes, zigzag(lng_units - previous_lng));
        previous_lat = lat_units;
        previous_lng = lng_units;
        if let Some(street) = doc.street_index {
            write_varint(&mut bytes, street as u64);
        }
        if let Some(number) = doc.number {
            let extra = number.extra();
            write_varint(
                &mut bytes,
                u64::from(number.major) * 2 + u64::from(extra != 0),
            );
            if extra != 0 {
                write_varint(&mut bytes, u64::from(extra));
            }
        }
    }

    let tokens: Vec<(&Vec<u8>, &Vec<u64>)> = postings.iter().collect();
    let restart_count = tokens.len().div_ceil(DICT_BLOCK);
    let mut entries = Vec::new();
    let mut lists = Vec::new();
    let mut restarts = vec![0u8; restart_count * RESTART_BYTES];
    for (index, (token, list)) in tokens.iter().enumerate() {
        let block = index % DICT_BLOCK;
        if block == 0 {
            let restart = (index / DICT_BLOCK) * RESTART_BYTES;
            restarts[restart..restart + 4].copy_from_slice(&(entries.len() as u32).to_le_bytes());
            restarts[restart + 4..restart + 8].copy_from_slice(&(lists.len() as u32).to_le_bytes());
        }
        let previous: &[u8] = if block == 0 { &[] } else { tokens[index - 1].0 };
        let lcp = previous
            .iter()
            .zip(token.iter())
            .take_while(|(left, right)| left == right)
            .count();
        let list_start = lists.len();
        let mut previous_id = 0;
        for &id in *list {
            write_varint(&mut lists, id - previous_id);
            previous_id = id;
        }
        write_varint(&mut entries, lcp as u64);
        write_varint(&mut entries, (token.len() - lcp) as u64);
        entries.extend_from_slice(&token[lcp..]);
        write_varint(&mut entries, list.len() as u64);
        write_varint(&mut entries, (lists.len() - list_start) as u64);
    }
    write_varint(&mut bytes, tokens.len() as u64);
    write_varint(&mut bytes, entries.len() as u64);
    write_varint(&mut bytes, restart_count as u64);
    bytes.extend_from_slice(&restarts);
    bytes.extend_from_slice(&entries);
    bytes.extend_from_slice(&lists);
    bytes
}

/// The decoded index of `docs`.
pub(crate) fn build(docs: &[SearchDoc]) -> SearchIndex {
    SearchIndex::decode(encode_search(docs)).expect("the test index decodes")
}

/// One address row for [`encode_addresses`].
pub(crate) struct AddressRow<'a> {
    pub street: &'a str,
    pub place: &'a str,
    pub number: HouseNumber,
    pub lat: f64,
    pub lng: f64,
}

/// A house number with neither a hyphen nor a letter.
pub(crate) fn plain_number(major: u32) -> HouseNumber {
    HouseNumber {
        major,
        minor: 0,
        suffix: 0,
    }
}

// JavaScript's `<` on strings: UTF-16 code unit order.
fn compare_text(left: &str, right: &str) -> std::cmp::Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

/// The ADDR bytes for `rows`, streets ordered by name then place and their doors by number.
pub(crate) fn encode_addresses(rows: &[AddressRow<'_>]) -> Vec<u8> {
    type Placed = (HouseNumber, i64, i64);
    let mut streets: Vec<(&str, &str, Vec<Placed>)> = Vec::new();
    for row in rows {
        let placed = (
            row.number,
            js_round(row.lat * COORD_SCALE) as i64,
            js_round(row.lng * COORD_SCALE) as i64,
        );
        match streets
            .iter_mut()
            .find(|(name, place, _)| *name == row.street && *place == row.place)
        {
            Some((.., addresses)) => addresses.push(placed),
            None => streets.push((row.street, row.place, vec![placed])),
        }
    }
    streets.sort_by(|left, right| {
        compare_text(left.0, right.0).then_with(|| compare_text(left.1, right.1))
    });
    for (.., addresses) in &mut streets {
        addresses.sort();
        addresses.dedup();
    }
    let mut names: Vec<&str> = streets.iter().map(|(name, ..)| *name).collect();
    names.sort_by(|left, right| compare_text(left, right));
    names.dedup();
    let mut places: Vec<&str> = streets.iter().map(|(_, place, _)| *place).collect();
    places.sort_by(|left, right| compare_text(left, right));
    places.dedup();

    let mut bytes = b"ADDR".to_vec();
    bytes.push(1);
    for blob in [names.join("\n"), places.join("\n")] {
        write_varint(&mut bytes, blob.len() as u64);
        bytes.extend_from_slice(blob.as_bytes());
    }
    write_varint(&mut bytes, streets.len() as u64);
    let position = |list: &[&str], item: &str| list.iter().position(|entry| *entry == item);
    for (name, place, addresses) in &streets {
        write_varint(&mut bytes, position(&names, name).unwrap_or(0) as u64);
        write_varint(&mut bytes, position(&places, place).unwrap_or(0) as u64);
        write_varint(&mut bytes, addresses.len() as u64);
        let (mut major, mut lat, mut lng) = (0i64, 0i64, 0i64);
        for (number, lat_units, lng_units) in addresses {
            let extra = number.extra();
            write_varint(
                &mut bytes,
                zigzag(i64::from(number.major) - major) * 2 + u64::from(extra != 0),
            );
            if extra != 0 {
                write_varint(&mut bytes, u64::from(extra));
            }
            write_varint(&mut bytes, zigzag(lat_units - lat));
            write_varint(&mut bytes, zigzag(lng_units - lng));
            major = i64::from(number.major);
            lat = *lat_units;
            lng = *lng_units;
        }
    }
    bytes
}

/// A street's words as indexed: as the sign writes it, as printed, and its numbers spelled out.
pub(crate) fn street_tokens(source: &str, pretty: &str) -> Vec<String> {
    let mut tokens = distinct(tokenize(source).into_iter().chain(tokenize(pretty)));
    for token in tokens.clone() {
        if let Some(value) = ordinal_value(&token) {
            for word in ordinal_words(value) {
                if !tokens.iter().any(|known| known == word) {
                    tokens.push(word.to_owned());
                }
            }
        }
    }
    tokens
}

/// A street document per ADDR street with doors, at their mean (`buildDocs([], addresses)`).
pub(crate) fn street_docs(addresses: &AddressIndex) -> Vec<SearchDoc> {
    let mut docs = Vec::new();
    for street in 0..addresses.street_count() {
        let houses = addresses.street_addresses(street);
        if houses.is_empty() {
            continue;
        }
        let name_id = addresses.street_name[street] as usize;
        let pretty = &addresses.names[name_id];
        let count = houses.len() as f64;
        docs.push(SearchDoc {
            name: pretty.clone(),
            kind: PlaceKind::Street,
            tokens: street_tokens(&addresses.source_names[name_id], pretty),
            lat: houses.iter().fold(0.0, |sum, house| sum + house.lat) / count,
            lng: houses.iter().fold(0.0, |sum, house| sum + house.lng) / count,
            prominence: 170,
            category: None,
            place_index: (!addresses.places.is_empty())
                .then_some(addresses.street_place[street] as usize),
            street_index: Some(street),
            number: None,
        });
    }
    docs
}

/// A whole region from its address file alone, its names being its streets.
pub(crate) fn region_of(addresses: Vec<u8>) -> PlaceIndex {
    let decoded = AddressIndex::decode(addresses.clone()).expect("the test addresses decode");
    PlaceIndex::from_files(encode_search(&street_docs(&decoded)), addresses)
        .expect("the test region decodes")
}

/// The web tests' seeded generator.
pub(crate) fn random(seed: u32) -> impl FnMut() -> f64 {
    let mut state = seed;
    move || {
        state = state.wrapping_add(0x6d2b_79f5);
        let mut mixed = (state ^ (state >> 15)).wrapping_mul(1 | state);
        mixed = mixed.wrapping_add((mixed ^ (mixed >> 7)).wrapping_mul(61 | mixed)) ^ mixed;
        f64::from(mixed ^ (mixed >> 14)) / 4_294_967_296.0
    }
}
