//! Names a point from a region's doors and names; with nothing near enough it answers `None`,
//! never a guess: ports web/src/search/reverse.ts.

use crate::place_addresses::AddressIndex;
use crate::place_format::{COORD_SCALE, PlaceKind, tokenize};
use crate::place_index::{PlaceIndex, SearchIndex};
use crate::snap::LatLng;

const METERS_PER_DEGREE_LAT: f64 = 111_320.0;
const METERS_PER_UNIT_LAT: f64 = METERS_PER_DEGREE_LAT / COORD_SCALE;

// A pin on a building is within a few tens of meters of its own number.
const AT_ADDRESS_METERS: f64 = 60.0;

// How far the street still names the point once the number is given up on.
const NEAR_STREET_METERS: f64 = 250.0;

// Squared, so only the open-space tiers (parks 235, transit 240) reach far: 20 m office, 240 m park.
const NAME_RADIUS_FLOOR: f64 = 20.0;
const NAME_RADIUS_SPAN: f64 = 250.0;
const MAX_PROMINENCE: f64 = 255.0;

// Sources file a place as one point, so without this a landmark loses to an office inside it.
const NAME_HEAD_START: f64 = 40.0;

// About as far as "near" carries on foot; past it open water gets named after the far shore.
const NEAR_NAME_METERS: f64 = 300.0;

// Neighborhoods are filed at their middle, so this is loose and only ever offered as "near".
const NEAR_NEIGHBORHOOD_METERS: f64 = 1000.0;

/// What a reverse lookup named a point with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReverseKind {
    /// A door out of the address file.
    Address,
    /// A document of the place index.
    Place(PlaceKind),
}

impl ReverseKind {
    /// The web's name for the kind: "address", or the document kind's.
    pub fn id(self) -> &'static str {
        match self {
            Self::Address => "address",
            Self::Place(kind) => kind.id(),
        }
    }
}

/// A point's name (`ReverseHit`); `at` false means something nearby, not the thing the point is on.
#[derive(Clone, Debug, PartialEq)]
pub struct ReverseHit {
    /// What named it.
    pub kind: ReverseKind,
    /// "605 E 14th St", "Katz's Delicatessen".
    pub name: String,
    /// The borough alone when merely near: "Manhattan", "205 E Houston St, Manhattan", or "".
    pub label: String,
    /// Where the named thing is, which is not the point asked about.
    pub lat: f64,
    /// Degrees east.
    pub lng: f64,
    /// How far the named thing is from the point.
    pub meters: f64,
    /// Whether the point is on the named thing rather than near it.
    pub at: bool,
}

struct NearestAddress {
    street: usize,
    name: String,
    place: String,
    lat: f64,
    lng: f64,
    meters: f64,
}

fn name_radius(prominence: u8) -> f64 {
    let share = f64::from(prominence) / MAX_PROMINENCE;
    NAME_RADIUS_FLOOR + NAME_RADIUS_SPAN * share * share
}

// An office gets a meter of head start, a shop nine, a park thirty-four.
fn head_start(prominence: u8) -> f64 {
    let share = f64::from(prominence) / MAX_PROMINENCE;
    NAME_HEAD_START * share * share
}

fn box_gap_units(low: i32, high: i32, at: f64) -> f64 {
    let (low, high) = (f64::from(low), f64::from(high));
    if at < low {
        low - at
    } else if at > high {
        at - high
    } else {
        0.0
    }
}

fn cosine_degrees(lat: f64) -> f64 {
    libm::cos((lat * std::f64::consts::PI) / 180.0)
}

// Streets are decoded nearest box first, stopping once a box is farther than the best address found.
fn nearest_address(
    addresses: &AddressIndex,
    lat: f64,
    lng: f64,
    within_meters: f64,
) -> Option<NearestAddress> {
    let meters_per_degree_lng = METERS_PER_DEGREE_LAT * cosine_degrees(lat);
    let meters_per_unit_lng = meters_per_degree_lng / COORD_SCALE;
    let lat_units = lat * COORD_SCALE;
    let lng_units = lng * COORD_SCALE;
    let mut candidates: Vec<(usize, f64)> = Vec::new();
    for street in 0..addresses.street_count() {
        let north = box_gap_units(
            addresses.min_lat_units[street],
            addresses.max_lat_units[street],
            lat_units,
        ) * METERS_PER_UNIT_LAT;
        let east = box_gap_units(
            addresses.min_lng_units[street],
            addresses.max_lng_units[street],
            lng_units,
        ) * meters_per_unit_lng;
        let meters = (north * north + east * east).sqrt();
        if meters <= within_meters {
            candidates.push((street, meters));
        }
    }
    candidates.sort_by(|left, right| left.1.total_cmp(&right.1));

    let mut best = None;
    let mut best_meters = within_meters;
    for (street, box_meters) in candidates {
        if box_meters > best_meters {
            break; // and every street behind it in the order is further still
        }
        for address in addresses.street_addresses(street) {
            let north = (address.lat - lat) * METERS_PER_DEGREE_LAT;
            let east = (address.lng - lng) * meters_per_degree_lng;
            let meters = (north * north + east * east).sqrt();
            if meters < best_meters {
                best_meters = meters;
                best = Some(NearestAddress {
                    street,
                    name: format!(
                        "{} {}",
                        address.number.format(),
                        addresses.street_display_name(street)
                    ),
                    place: addresses
                        .place(Some(addresses.street_place[street] as usize))
                        .unwrap_or_default()
                        .to_owned(),
                    lat: address.lat,
                    lng: address.lng,
                    meters,
                });
            }
        }
    }
    best
}

#[derive(Default)]
struct NearestNames {
    // The nearest document whose radius covers the point, after head starts: (doc, meters, rank).
    owner: Option<(usize, f64, f64)>,
    // The two answers left when nothing owns the point: (doc, meters).
    nearest: Option<(usize, f64)>,
    neighborhood: Option<(usize, f64)>,
}

// Streets and neighborhoods are filed at the mean of their ground, so that distance means little.
fn nearest_names(index: &SearchIndex, lat: f64, lng: f64) -> NearestNames {
    let meters_per_unit_lng = METERS_PER_UNIT_LAT * cosine_degrees(lat);
    let lat_units = lat * COORD_SCALE;
    let lng_units = lng * COORD_SCALE;
    let mut found = NearestNames::default();
    // A name with no words is in no posting list, so unsearchable; older files still have some.
    let findable = |doc: usize| !tokenize(&index.doc_name(doc)).is_empty();
    for doc in 0..index.doc_count {
        let kind = index.kinds[doc];
        if kind == PlaceKind::Street {
            continue;
        }
        let north = (f64::from(index.lat_units[doc]) - lat_units) * METERS_PER_UNIT_LAT;
        let east = (f64::from(index.lng_units[doc]) - lng_units) * meters_per_unit_lng;
        let meters = (north * north + east * east).sqrt();
        if kind == PlaceKind::Neighborhood {
            if found
                .neighborhood
                .is_none_or(|(_, nearest)| meters < nearest)
                && findable(doc)
            {
                found.neighborhood = Some((doc, meters));
            }
            continue;
        }
        let prominence = index.prominence[doc];
        let rank = meters - head_start(prominence);
        if meters <= name_radius(prominence)
            && found.owner.is_none_or(|(_, _, best)| rank < best)
            && findable(doc)
        {
            found.owner = Some((doc, meters, rank));
        }
        if found.nearest.is_none_or(|(_, nearest)| meters < nearest) && findable(doc) {
            found.nearest = Some((doc, meters));
        }
    }
    found
}

fn document_hit(places: &PlaceIndex, doc: usize, meters: f64, at: bool) -> ReverseHit {
    let index = &places.names;
    let position = index.doc_at(doc);
    ReverseHit {
        kind: ReverseKind::Place(index.kinds[doc]),
        name: index.doc_name(doc),
        label: if at {
            index.doc_label(&places.addresses, doc)
        } else {
            places
                .addresses
                .place(index.doc_place(doc))
                .unwrap_or_default()
                .to_owned()
        },
        lat: position.lat,
        lng: position.lng,
        meters,
        at,
    }
}

// The street (without a number) or a walkable name, whichever is nearer, else the neighborhood.
fn nearby_hit(
    places: &PlaceIndex,
    names: &NearestNames,
    address: Option<NearestAddress>,
) -> Option<ReverseHit> {
    let named = names
        .nearest
        .filter(|&(_, meters)| meters <= NEAR_NAME_METERS);
    if let Some(address) =
        address.filter(|address| named.is_none_or(|(_, meters)| address.meters <= meters))
    {
        let addresses = &places.addresses;
        Some(ReverseHit {
            kind: ReverseKind::Place(PlaceKind::Street),
            name: addresses.street_display_name(address.street).to_owned(),
            label: addresses
                .place(Some(addresses.street_place[address.street] as usize))
                .unwrap_or_default()
                .to_owned(),
            lat: address.lat,
            lng: address.lng,
            meters: address.meters,
            at: false,
        })
    } else if let Some((doc, meters)) = named {
        Some(document_hit(places, doc, meters, false))
    } else {
        names
            .neighborhood
            .filter(|&(_, meters)| meters <= NEAR_NEIGHBORHOOD_METERS)
            .map(|(doc, meters)| document_hit(places, doc, meters, false))
    }
}

impl PlaceIndex {
    /// What a point is, or is near (`reverseCity`); `None` where nothing is near enough.
    pub fn reverse(&self, at: LatLng) -> Option<ReverseHit> {
        let LatLng { lat, lng } = at;
        let address = nearest_address(&self.addresses, lat, lng, NEAR_STREET_METERS);
        let names = nearest_names(&self.names, lat, lng);
        match address {
            // A name must be nearer than the door after its head start to win.
            Some(address)
                if address.meters <= AT_ADDRESS_METERS
                    && names
                        .owner
                        .is_none_or(|(_, _, rank)| address.meters <= rank) =>
            {
                Some(ReverseHit {
                    kind: ReverseKind::Address,
                    name: address.name,
                    label: address.place,
                    lat: address.lat,
                    lng: address.lng,
                    meters: address.meters,
                    at: true,
                })
            }
            address => match names.owner {
                Some((doc, meters, _)) => Some(document_hit(self, doc, meters, true)),
                None => nearby_hit(self, &names, address),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use super::*;

    // Reverse naming checked against the shipped artifacts, since only real files have the real
    // tenants; a checkout without web/public's data skips (SCENIC_PUBLIC_DIR points elsewhere).
    fn load(region: &str) -> Option<PlaceIndex> {
        let public = std::env::var_os("SCENIC_PUBLIC_DIR").map_or_else(
            || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../web/public"),
            PathBuf::from,
        );
        let search = std::fs::read(public.join(format!("search/{region}.bin.gz"))).ok();
        let addresses = std::fs::read(public.join(format!("addresses/{region}.bin.gz"))).ok();
        match (search, addresses) {
            (Some(search), Some(addresses)) => {
                Some(PlaceIndex::decode(&search, &addresses).expect("the region decodes"))
            }
            _ => {
                eprintln!(
                    "{region}: skipped, no search files under {}",
                    public.display()
                );
                None
            }
        }
    }

    fn meters_apart(left: LatLng, right: LatLng) -> f64 {
        let north = (left.lat - right.lat) * 111_320.0;
        let east = (left.lng - right.lng) * 111_320.0 * cosine_degrees(left.lat);
        north.hypot(east)
    }

    struct Named {
        at: (f64, f64),
        // `None` without `kind` expects no answer; with one, any real answer where the tenant isn't a promise.
        name: Option<&'static str>,
        kind: Option<ReverseKind>,
        standing: Option<bool>,
        why: &'static str,
    }

    const fn named(
        at: (f64, f64),
        name: Option<&'static str>,
        kind: Option<ReverseKind>,
        standing: Option<bool>,
        why: &'static str,
    ) -> Named {
        Named {
            at,
            name,
            kind,
            standing,
            why,
        }
    }

    const PLACE: Option<ReverseKind> = Some(ReverseKind::Place(PlaceKind::Place));

    const NYC_NAMED: [Named; 8] = [
        named(
            (40.72226, -73.98741),
            Some("Katz's Delicatessen"),
            PLACE,
            None,
            "a tap on a shop is the shop, not the number over the door",
        ),
        named(
            (40.74844, -73.98566),
            Some("Empire State Building"),
            Some(ReverseKind::Place(PlaceKind::Landmark)),
            None,
            "the tower, not the valuation firm filed at the same point",
        ),
        named(
            (40.7812, -73.9665),
            Some("Great Lawn"),
            PLACE,
            None,
            "the lawn you are standing on, not a house number on Fifth Avenue",
        ),
        named(
            (40.8547, -73.8158),
            Some("Pelham Bay Park"),
            PLACE,
            None,
            "and the park itself where nothing smaller is nearer",
        ),
        named(
            (40.742, -73.9585),
            Some("2-16 Borden Avenue"),
            Some(ReverseKind::Address),
            None,
            "Queens' hyphenated numbers come back written the way they are written",
        ),
        named(
            (40.615, -73.825),
            Some("Jamaica Bay Wildlife Refuge"),
            None,
            Some(false),
            "nothing owns a marsh, so the refuge is offered as somewhere NEAR",
        ),
        named(
            (40.66, -74.05),
            None,
            None,
            None,
            "the honest answer in the middle of the harbor is nothing at all",
        ),
        named(
            (40.4, -73.8),
            None,
            None,
            None,
            "and off the map entirely it is still nothing, never a distant door",
        ),
    ];

    const SF_NAMED: [Named; 4] = [
        named(
            (37.7594, -122.5107),
            Some("Ocean Beach"),
            PLACE,
            None,
            "the beach covers the ground it is filed at the middle of",
        ),
        named(
            (37.7544, -122.4477),
            Some("Marview Way"),
            Some(ReverseKind::Place(PlaceKind::Street)),
            Some(false),
            "no number is close enough on a hillside, so the street is what is left",
        ),
        named(
            (37.7955, -122.3937),
            None,
            PLACE,
            Some(true),
            "something real is there; which tenant Overture filed is not a promise",
        ),
        named(
            (37.76, -122.53),
            None,
            None,
            None,
            "water is nothing in either region",
        ),
    ];

    fn check(region: &PlaceIndex, case: &Named) {
        let (lat, lng) = case.at;
        let hit = region.reverse(LatLng { lat, lng });
        if case.name.is_none() && case.kind.is_none() {
            assert!(hit.is_none(), "named {hit:?} — {}", case.why);
            return;
        }
        let hit = hit.unwrap_or_else(|| panic!("answered nothing — {}", case.why));
        let said = format!("named {hit:?} — {}", case.why);
        if let Some(name) = case.name {
            assert_eq!(hit.name, name, "{said}");
        }
        if let Some(kind) = case.kind {
            assert_eq!(hit.kind, kind, "{said}");
        }
        assert_eq!(hit.at, case.standing.unwrap_or(true), "{said}");
    }

    #[test]
    fn named_points_are_named_as_the_web_names_them() {
        for (region, cases) in [("nyc", &NYC_NAMED[..]), ("sf", &SF_NAMED[..])] {
            if let Some(index) = load(region) {
                for case in cases {
                    check(&index, case);
                }
            }
        }
    }

    // Each address from its own doorstep must return itself or something real at the same spot.
    fn own_doorstep(region: &PlaceIndex, name: &str) {
        let addresses = &region.addresses;
        let street_count = addresses.street_count();
        let mut numbered = 0;
        for step in 0..200 {
            let street = (step * 7919) % street_count;
            let run = addresses.street_addresses(street);
            let address = run[run.len() / 2];
            let door = LatLng {
                lat: address.lat,
                lng: address.lng,
            };
            let hit = region
                .reverse(door)
                .unwrap_or_else(|| panic!("{name}: nothing at {door:?}"));
            let apart = meters_apart(
                LatLng {
                    lat: hit.lat,
                    lng: hit.lng,
                },
                door,
            );
            assert!(apart < 60.0, "{name}: {hit:?} is {apart} m from {door:?}");
            if hit.kind == ReverseKind::Address {
                numbered += 1;
                // Unless at the very same point: blocks can share a coordinate, and corners are filed per street.
                let on_street = addresses.street_display_name(street);
                assert!(
                    hit.name.ends_with(on_street) || hit.meters < 5.0,
                    "{name}: stood at {} {on_street} and was told {hit:?}",
                    address.number.format()
                );
            }
        }
        assert!(numbered > 100, "{name}: {numbered} doors named by number");
    }

    #[test]
    fn a_point_on_a_building_is_that_building() {
        for region in ["nyc", "sf"] {
            if let Some(index) = load(region) {
                own_doorstep(&index, region);
            }
        }
    }

    fn grid_point(step: usize) -> LatLng {
        LatLng {
            lat: 40.62 + ((step * 37) % 200) as f64 / 1000.0,
            lng: -74.03 + ((step * 53) % 260) as f64 / 1000.0,
        }
    }

    #[test]
    fn no_house_number_is_ever_invented_and_naming_a_point_costs_milliseconds() {
        let Some(nyc) = load("nyc") else {
            return;
        };
        let mut checked = 0;
        for step in 0..120 {
            let Some(hit) = nyc.reverse(grid_point(step)) else {
                continue;
            };
            if hit.kind != ReverseKind::Address {
                continue;
            }
            checked += 1;
            let at = LatLng {
                lat: hit.lat,
                lng: hit.lng,
            };
            let found = &nyc.query(&hit.name, at, 1)[0];
            assert_eq!(
                found.exact,
                Some(true),
                "{} is not a number the file has",
                hit.name
            );
            let moved = meters_apart(
                LatLng {
                    lat: found.lat,
                    lng: found.lng,
                },
                at,
            );
            assert!(moved < 30.0, "{} moved", hit.name);
        }
        assert!(checked > 20);

        // A loose floor under "not a network round trip".
        let mut times: Vec<f64> = (0..200)
            .map(|step| {
                let started = Instant::now();
                nyc.reverse(grid_point(step));
                started.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        times.sort_by(f64::total_cmp);
        assert!(
            times[times.len() / 2] < 25.0,
            "median {} ms",
            times[times.len() / 2]
        );
    }
}
