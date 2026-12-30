//! Reads ADDR, every street address of a region, decoding a street's run only on demand: ports
//! web/src/search/addresses.ts.
//!
//! Layout (web/src/search/address-format.ts), LEB128 varints: "ADDR", a format byte, the
//! "\n"-joined street names and places, then per street its name and place ordinals and a run of
//! addresses ascending by number, deltas zigzagged in 1e-5 degree units.

use std::sync::LazyLock;

use regex::Regex;

use crate::error::DecodeError;
use crate::place_dictionary::{read_varint, unzigzag};
use crate::place_format::{COORD_SCALE, HouseNumber, js_regex, js_trim};
use crate::street_names::prettify_street_name;

const ADDRESS_MAGIC: &[u8; 4] = b"ADDR";
const ADDRESS_FORMAT: u8 = 1;

/// One door.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Address {
    pub number: HouseNumber,
    pub lat: f64,
    pub lng: f64,
}

/// A region's addresses; streets sharing a name differ by place (NYC has five Court Streets).
pub(crate) struct AddressIndex {
    /// Prettified, which is what the search box shows.
    pub names: Vec<String>,
    /// As the city publishes them; only the tests' index builder reads them.
    #[cfg_attr(not(test), allow(dead_code))]
    pub source_names: Vec<String>,
    /// Empty for a region that is one place, and then no street carries one.
    pub places: Vec<String>,
    pub street_name: Vec<u32>,
    pub street_place: Vec<u32>,
    starts: Vec<usize>,
    // Per-street address box in 1e-5 degree units, so reverse lookup skips far streets.
    pub min_lat_units: Vec<i32>,
    pub max_lat_units: Vec<i32>,
    pub min_lng_units: Vec<i32>,
    pub max_lng_units: Vec<i32>,
    bytes: Vec<u8>,
}

// A street with no addresses reports the origin, an ocean from every region.
#[derive(Default)]
struct StreetBounds {
    min_lat: i64,
    max_lat: i64,
    min_lng: i64,
    max_lng: i64,
}

fn read_run(bytes: &[u8], cursor: &mut usize, mut into: Option<&mut Vec<Address>>) -> StreetBounds {
    let count = read_varint(bytes, cursor);
    let mut major: i64 = 0;
    let mut lat_units: i64 = 0;
    let mut lng_units: i64 = 0;
    let mut bounds = StreetBounds::default();
    for index in 0..count {
        let packed = read_varint(bytes, cursor);
        // The low bit says a minor number or a letter suffix rides in the next varint.
        let extra = if packed % 2 == 1 {
            read_varint(bytes, cursor)
        } else {
            0
        };
        major += unzigzag(packed / 2);
        lat_units += unzigzag(read_varint(bytes, cursor));
        lng_units += unzigzag(read_varint(bytes, cursor));
        if index == 0 {
            bounds = StreetBounds {
                min_lat: lat_units,
                max_lat: lat_units,
                min_lng: lng_units,
                max_lng: lng_units,
            };
        } else {
            bounds.min_lat = bounds.min_lat.min(lat_units);
            bounds.max_lat = bounds.max_lat.max(lat_units);
            bounds.min_lng = bounds.min_lng.min(lng_units);
            bounds.max_lng = bounds.max_lng.max(lng_units);
        }
        if let Some(into) = into.as_deref_mut() {
            into.push(Address {
                number: HouseNumber::unpack(major as u32, extra as u32),
                lat: lat_units as f64 / COORD_SCALE,
                lng: lng_units as f64 / COORD_SCALE,
            });
        }
        // A cut file stops here rather than spinning through a garbage count.
        if *cursor > bytes.len() {
            break;
        }
    }
    bounds
}

/// A "\n"-joined blob; empty is no entries, not one empty string.
pub(crate) fn read_blob(bytes: &[u8], cursor: &mut usize) -> Vec<String> {
    let length = read_varint(bytes, cursor) as usize;
    let end = cursor.saturating_add(length).min(bytes.len());
    let text = String::from_utf8_lossy(bytes.get(*cursor..end).unwrap_or_default()).into_owned();
    *cursor = cursor.saturating_add(length);
    if text.is_empty() {
        Vec::new()
    } else {
        text.split('\n').map(str::to_owned).collect()
    }
}

impl AddressIndex {
    /// Decodes an ungzipped ADDR file.
    pub fn decode(bytes: Vec<u8>) -> Result<Self, DecodeError> {
        if bytes.get(..4) != Some(ADDRESS_MAGIC.as_slice()) {
            return Err(DecodeError::BadMagic { expected: "ADDR" });
        }
        let format = bytes.get(4).copied().unwrap_or(0);
        if format != ADDRESS_FORMAT {
            return Err(DecodeError::UnsupportedVersion {
                format: "ADDR",
                found: u32::from(format),
                supported: u32::from(ADDRESS_FORMAT),
            });
        }
        let mut cursor = ADDRESS_MAGIC.len() + 1;
        let source_names = read_blob(&bytes, &mut cursor);
        let names = source_names
            .iter()
            .map(|name| prettify_street_name(name))
            .collect();
        let places = read_blob(&bytes, &mut cursor);
        let street_count = read_varint(&bytes, &mut cursor) as usize;
        if street_count > bytes.len() {
            return Err(DecodeError::Truncated { what: "ADDR" });
        }
        let mut index = Self {
            names,
            source_names,
            places,
            street_name: Vec::with_capacity(street_count),
            street_place: Vec::with_capacity(street_count),
            starts: Vec::with_capacity(street_count + 1),
            min_lat_units: Vec::with_capacity(street_count),
            max_lat_units: Vec::with_capacity(street_count),
            min_lng_units: Vec::with_capacity(street_count),
            max_lng_units: Vec::with_capacity(street_count),
            bytes: Vec::new(),
        };
        for _ in 0..street_count {
            index
                .street_name
                .push(read_varint(&bytes, &mut cursor) as u32);
            index
                .street_place
                .push(read_varint(&bytes, &mut cursor) as u32);
            index.starts.push(cursor);
            let bounds = read_run(&bytes, &mut cursor, None);
            index.min_lat_units.push(bounds.min_lat as i32);
            index.max_lat_units.push(bounds.max_lat as i32);
            index.min_lng_units.push(bounds.min_lng as i32);
            index.max_lng_units.push(bounds.max_lng as i32);
            if cursor > bytes.len() {
                return Err(DecodeError::Truncated { what: "ADDR" });
            }
        }
        index.starts.push(cursor);
        index.bytes = bytes;
        Ok(index)
    }

    /// How many streets (name and place pairs) the file has.
    pub fn street_count(&self) -> usize {
        self.street_name.len()
    }

    /// A street's addresses, ascending by number.
    pub fn street_addresses(&self, street: usize) -> Vec<Address> {
        let mut addresses = Vec::new();
        if let Some(&start) = self.starts.get(street) {
            read_run(&self.bytes, &mut start.clone(), Some(&mut addresses));
        }
        addresses
    }

    /// A street's display name.
    pub fn street_display_name(&self, street: usize) -> &str {
        self.street_name
            .get(street)
            .and_then(|&name| self.names.get(name as usize))
            .map_or("", String::as_str)
    }

    /// A place by index, or `None` past the blob (including every index of a one-place region).
    pub fn place(&self, place: Option<usize>) -> Option<&str> {
        place
            .and_then(|place| self.places.get(place))
            .map(String::as_str)
    }
}

/// A query that opens with a house number.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AddressQuery {
    pub number: HouseNumber,
    pub street: String,
}

/// A number then a street; the number must be one token: "269 B Street" is house 269 on B Street.
pub(crate) fn parse_address_query(query: &str) -> Option<AddressQuery> {
    static ADDRESS_QUERY: LazyLock<Regex> = LazyLock::new(|| {
        js_regex(r"^([0-9]{1,7}(?:-[0-9]{1,4})?[A-Za-z]?)[{S}]+([^\n\r\x{2028}\x{2029}]+)$")
    });
    let found = ADDRESS_QUERY.captures(js_trim(query))?;
    let number = HouseNumber::parse(&found[1])?;
    Some(AddressQuery {
        number,
        street: js_trim(&found[2]).to_owned(),
    })
}

// Queens' block number dominates: 12-34 and 12-36 are neighbors, 12-34 and 13-02 are not.
const BLOCK_SPAN: i64 = 10000;

fn number_key(number: &HouseNumber) -> i64 {
    i64::from(number.major) * BLOCK_SPAN + i64::from(number.minor)
}

fn number_distance(left: &HouseNumber, right: &HouseNumber) -> i64 {
    (number_key(left) - number_key(right)).abs()
}

/// The exact number or the nearer neighbor, and whether it is exact; past either end is `None`:
/// 9999 Broadway isn't at its top.
pub(crate) fn find_number(addresses: &[Address], wanted: &HouseNumber) -> Option<(Address, bool)> {
    let mut below: Option<&Address> = None;
    let mut above: Option<&Address> = None;
    for address in addresses {
        match address.number.cmp(wanted) {
            std::cmp::Ordering::Equal => return Some((*address, true)),
            std::cmp::Ordering::Less => below = Some(address),
            std::cmp::Ordering::Greater => {
                above = Some(address);
                break;
            }
        }
    }
    let (below, above) = (below?, above?);
    let nearer = if number_distance(&below.number, wanted) <= number_distance(&above.number, wanted)
    {
        below
    } else {
        above
    };
    Some((*nearer, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::js::js_round;
    use crate::place_index::{PlaceHit, PlaceIndex};
    use crate::place_test_files::{region_of, write_varint, zigzag};
    use crate::snap::LatLng;

    // Raw ADDR bytes written here, not by the builder, so these hold whatever the pipeline does.
    struct Street<'a> {
        name: &'a str,  // as the source publishes it, which is upper case
        place: &'a str, // "" for a region that is one place
        addresses: &'a [(&'a str, f64, f64)],
    }

    fn file_of(streets: &[Street<'_>]) -> Vec<u8> {
        let mut names: Vec<&str> = Vec::new();
        let mut places: Vec<&str> = Vec::new();
        for street in streets {
            if !names.contains(&street.name) {
                names.push(street.name);
            }
            if !street.place.is_empty() && !places.contains(&street.place) {
                places.push(street.place);
            }
        }
        let mut bytes = b"ADDR".to_vec();
        bytes.push(ADDRESS_FORMAT);
        for blob in [names.join("\n"), places.join("\n")] {
            write_varint(&mut bytes, blob.len() as u64);
            bytes.extend_from_slice(blob.as_bytes());
        }
        write_varint(&mut bytes, streets.len() as u64);
        for street in streets {
            let position = |list: &[&str], item: &str| list.iter().position(|entry| *entry == item);
            write_varint(
                &mut bytes,
                position(&names, street.name).unwrap_or(0) as u64,
            );
            write_varint(
                &mut bytes,
                position(&places, street.place).unwrap_or(0) as u64,
            );
            write_varint(&mut bytes, street.addresses.len() as u64);
            let (mut major, mut lat_units, mut lng_units) = (0i64, 0i64, 0i64);
            for &(written, lat, lng) in street.addresses {
                let number = HouseNumber::parse(written).expect("a house number");
                let extra = number.extra();
                write_varint(
                    &mut bytes,
                    zigzag(i64::from(number.major) - major) * 2 + u64::from(extra != 0),
                );
                if extra != 0 {
                    write_varint(&mut bytes, u64::from(extra));
                }
                let next_lat = js_round(lat * COORD_SCALE) as i64;
                let next_lng = js_round(lng * COORD_SCALE) as i64;
                write_varint(&mut bytes, zigzag(next_lat - lat_units));
                write_varint(&mut bytes, zigzag(next_lng - lng_units));
                major = i64::from(number.major);
                lat_units = next_lat;
                lng_units = next_lng;
            }
        }
        bytes
    }

    // Two of these Court Streets are two boroughs apart.
    fn nyc() -> PlaceIndex {
        region_of(file_of(&[
            Street {
                name: "31 AVE",
                place: "Queens",
                addresses: &[("12-34", 40.7601, -73.9101), ("12-40", 40.7602, -73.9102)],
            },
            Street {
                name: "5 AVE",
                place: "Manhattan",
                addresses: &[("350", 40.7484, -73.9857), ("360", 40.7488, -73.9855)],
            },
            Street {
                name: "BROADWAY",
                place: "Manhattan",
                addresses: &[
                    ("119", 40.7101, -74.0101),
                    ("123", 40.7102, -74.0102),
                    ("131", 40.7103, -74.0103),
                ],
            },
            Street {
                name: "COURT ST",
                place: "Brooklyn",
                addresses: &[("300", 40.6881, -73.9931), ("312", 40.6882, -73.9932)],
            },
            Street {
                name: "COURT ST",
                place: "Staten Island",
                addresses: &[("308", 40.6401, -74.0761), ("312", 40.6402, -74.0762)],
            },
            Street {
                name: "LONE PL",
                place: "Manhattan",
                addresses: &[("7", 40.72, -74.02)],
            },
            Street {
                name: "W  239 ST", // two internal spaces, as the source writes it
                place: "Bronx",
                addresses: &[("200", 40.8891, -73.9051)],
            },
        ]))
    }

    // San Francisco is one place and ships an empty place blob.
    fn sf() -> PlaceIndex {
        region_of(file_of(&[Street {
            name: "AVILA ST",
            place: "",
            addresses: &[("269", 37.8001, -122.4401), ("269B", 37.8002, -122.4402)],
        }]))
    }

    const DOWNTOWN: LatLng = LatLng {
        lat: 40.71,
        lng: -74.01,
    };
    const AVILA: LatLng = LatLng {
        lat: 37.8,
        lng: -122.44,
    };

    fn line(hit: &PlaceHit) -> String {
        [hit.name.as_str(), hit.label.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn answers(region: &PlaceIndex, text: &str, center: LatLng) -> Vec<PlaceHit> {
        region.query(text, center, 5)
    }

    // Only the doors: street rows the same query matches are not addresses.
    fn doors(region: &PlaceIndex, text: &str, center: LatLng) -> Vec<PlaceHit> {
        answers(region, text, center)
            .into_iter()
            .filter(|hit| hit.exact.is_some())
            .collect()
    }

    fn lines(hits: &[PlaceHit]) -> Vec<String> {
        hits.iter().map(line).collect()
    }

    #[test]
    fn a_house_number_the_file_has_is_the_answer_at_its_own_coordinates() {
        let hit = &doors(&nyc(), "123 Broadway", DOWNTOWN)[0];
        assert_eq!(line(hit), "123 Broadway, Manhattan");
        assert_eq!(hit.exact, Some(true));
        assert!((hit.lat - 40.7102).abs() < 5e-6);
        assert!((hit.lng - -74.0102).abs() < 5e-6);
    }

    #[test]
    fn a_number_the_street_lacks_comes_back_as_the_nearest_one_under_its_real_number() {
        let hit = &doors(&nyc(), "121 Broadway", DOWNTOWN)[0];
        assert_eq!(line(hit), "119 Broadway, Manhattan");
        assert_eq!(hit.exact, Some(false));
        assert!((hit.lat - 40.7101).abs() < 5e-6);
    }

    #[test]
    fn a_number_past_the_end_of_the_street_is_not_answered_at_all() {
        assert!(doors(&nyc(), "9999 Broadway", DOWNTOWN).is_empty());
    }

    // One of these is in Brooklyn and one isn't; picking either for the reader would be wrong half the time.
    #[test]
    fn a_name_several_streets_share_answers_with_every_one_of_them_each_labeled() {
        let hits = doors(&nyc(), "312 Court St", DOWNTOWN);
        let mut found = lines(&hits);
        found.sort();
        assert_eq!(
            found,
            [
                "312 Court Street, Brooklyn",
                "312 Court Street, Staten Island"
            ]
        );
        assert!(hits.iter().all(|hit| hit.exact == Some(true)));
    }

    #[test]
    fn naming_the_borough_picks_that_one_street_and_drops_the_others() {
        let region = nyc();
        assert_eq!(
            lines(&doors(&region, "312 Court St Brooklyn", DOWNTOWN)),
            ["312 Court Street, Brooklyn"]
        );
        // As the list writes it, which is how a reader will type it back.
        assert_eq!(
            lines(&doors(&region, "312 Court Street, Staten Island", DOWNTOWN)),
            ["312 Court Street, Staten Island"]
        );
    }

    // Stripping it would leave nothing to search for.
    #[test]
    fn a_place_name_on_its_own_is_not_stripped() {
        assert!(doors(&nyc(), "312 Brooklyn", DOWNTOWN).is_empty());
    }

    #[test]
    fn the_map_center_decides_which_of_them_comes_first() {
        let region = nyc();
        let first = |lat: f64, lng: f64| {
            doors(&region, "312 Court St", LatLng { lat, lng })[0]
                .label
                .clone()
        };
        assert_eq!(first(40.64, -74.08), "Staten Island");
        assert_eq!(first(40.69, -73.99), "Brooklyn");
    }

    #[test]
    fn a_region_that_is_one_place_says_nothing_about_which_place_it_is() {
        assert_eq!(
            line(&doors(&sf(), "269 Avila St", AVILA)[0]),
            "269 Avila Street"
        );
    }

    // The list prints "5th Avenue" and the sign says "5 AV".
    #[test]
    fn a_numbered_street_answers_to_the_sign_as_well_as_to_what_we_print() {
        let region = nyc();
        for query in ["350 5 Av", "350 5 AVE", "350 5th Ave", "350 fifth ave"] {
            let hit = &doors(&region, query, DOWNTOWN)[0];
            assert_eq!(line(hit), "350 5th Avenue, Manhattan", "{query}");
            assert_eq!(hit.exact, Some(true));
        }
    }

    #[test]
    fn a_run_of_whitespace_in_the_source_name_is_one_space_to_a_search() {
        let hit = &doors(&nyc(), "200 W 239 St", DOWNTOWN)[0];
        assert_eq!(line(hit), "200 West 239th Street, Bronx");
        assert_eq!(hit.exact, Some(true));
    }

    #[test]
    fn a_queens_hyphenated_number_is_one_number_not_two() {
        let hit = &doors(&nyc(), "12-34 31st Av", DOWNTOWN)[0];
        assert_eq!(line(hit), "12-34 31st Avenue, Queens");
        assert_eq!(hit.exact, Some(true));
        assert!((hit.lng - -73.9101).abs() < 5e-6);
    }

    #[test]
    fn the_block_number_decides_which_neighbor_is_nearest_not_the_digits_after_it() {
        let hit = &doors(&nyc(), "12-38 31st Av", DOWNTOWN)[0];
        assert_eq!(line(hit), "12-40 31st Avenue, Queens");
        assert_eq!(hit.exact, Some(false));
    }

    #[test]
    fn a_letter_suffix_is_part_of_the_number() {
        let hit = &doors(&sf(), "269B Avila St", AVILA)[0];
        assert_eq!(line(hit), "269B Avila Street");
        assert_eq!(hit.exact, Some(true));
        assert!((hit.lat - 37.8002).abs() < 5e-6);
    }

    #[test]
    fn a_street_with_one_address_answers_for_it_and_for_nothing_else() {
        let region = nyc();
        let hit = &doors(&region, "7 Lone Pl", DOWNTOWN)[0];
        assert_eq!(line(hit), "7 Lone Place, Manhattan");
        assert_eq!(hit.exact, Some(true));
        assert!(doors(&region, "9 Lone Pl", DOWNTOWN).is_empty());
    }

    #[test]
    fn a_street_the_file_has_never_heard_of_has_no_addresses_on_it() {
        assert!(doors(&nyc(), "123 Nowhere Ave", DOWNTOWN).is_empty());
    }

    #[test]
    fn the_door_outranks_the_street_it_is_on() {
        let hits = answers(&nyc(), "123 Broadway", DOWNTOWN);
        assert_eq!(line(&hits[0]), "123 Broadway, Manhattan");
        assert!(
            hits.iter()
                .any(|hit| hit.exact.is_none() && hit.name == "Broadway")
        );
    }

    #[test]
    fn a_query_with_no_house_number_is_not_an_address_query() {
        let hits = answers(&nyc(), "Broadway", DOWNTOWN);
        assert_eq!(
            hits.iter().map(|hit| hit.name.as_str()).collect::<Vec<_>>(),
            ["Broadway"]
        );
        assert!(hits.iter().all(|hit| hit.exact.is_none()));
    }

    #[test]
    fn an_address_query_is_a_number_then_a_street() {
        let parsed = parse_address_query(" 269 B Street ").expect("an address");
        assert_eq!(parsed.number.format(), "269");
        assert_eq!(parsed.street, "B Street");
        assert_eq!(parse_address_query("Broadway"), None);
    }
}
