//! Helpers shared by the golden tests: where the fixtures and the local city files live, and how
//! to load a city the way the golden script did.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use scenic_core::{
    CityConfig, CityFeeds, DecodeError, Factor, FerrySchedule, Graph, GraphIdentity, LatLng,
    LocalClock, PollenFeed, PollenIndex, PollenInputs, PollenTable, RouteResult, ShadeBins,
    ShadeInputs, ShedHistory, Snap, SnapIndex, TransitSchedule, gunzip,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const CITIES: [&str; 4] = ["nyc", "sf", "stl", "phl"];
// Relative; the costs are sums of a few thousand terms in the same order as the TS.
pub const TOLERANCE: f64 = 1e-9;

pub fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A file under web/public; SCENIC_PUBLIC_DIR points a second workspace at the main checkout's copy.
pub fn public(path: &str) -> PathBuf {
    std::env::var_os("SCENIC_PUBLIC_DIR")
        .map_or_else(|| repo().join("web/public"), PathBuf::from)
        .join(path)
}

pub fn read_json(path: &Path) -> Value {
    let bytes = fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_slice(&bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

pub fn number(value: &Value) -> f64 {
    value
        .as_f64()
        .unwrap_or_else(|| panic!("{value} is not a number"))
}

/// Why a city can't be checked on this machine, or None when every recorded input is on disk as written.
pub fn stale_input(golden: &Value) -> Option<String> {
    stale_input_in(golden, &public(""))
}

/// The same, with the inputs read under `root`.
pub fn stale_input_in(golden: &Value, root: &Path) -> Option<String> {
    let inputs = golden["inputs"].as_object()?;
    for (path, record) in inputs {
        let Ok(bytes) = fs::read(root.join(path)) else {
            return Some(format!("{} is missing", root.join(path).display()));
        };
        let digest: String = Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if record["sha256"].as_str() != Some(digest.as_str()) {
            return Some(format!(
                "{} has changed since the golden answers were written",
                root.join(path).display()
            ));
        }
    }
    None
}

pub fn city_config(city: &str) -> (CityConfig, bool) {
    let cities = read_json(&repo().join("shared/fixtures/cities.json"));
    let entry = cities["cities"]
        .as_array()
        .and_then(|cities| cities.iter().find(|entry| entry["id"] == city))
        .unwrap_or_else(|| panic!("{city} is not in cities.json"));
    let config = CityConfig {
        center: (
            number(&entry["center"]["lat"]),
            number(&entry["center"]["lng"]),
        ),
        evergreen: entry["evergreen"].as_bool().unwrap_or(false),
        max_ferry_wait_seconds: entry["maxFerryWaitSeconds"].as_f64(),
        max_transit_wait_seconds: entry["maxTransitWaitSeconds"].as_f64(),
    };
    let has_pollen = entry["overlays"]
        .as_array()
        .is_some_and(|overlays| overlays.iter().any(|layer| layer == "pollen"));
    (config, has_pollen)
}

pub fn feeds(city: &str, has_pollen: bool) -> CityFeeds {
    let read = |path: &str| fs::read(public(path)).ok();
    let transit = read(&format!("transit-schedule/{city}.bin"))
        .map(|bytes| TransitSchedule::from_bytes(&bytes, None).expect("transit schedule"));
    let ferries = read(&format!("ferry-schedule/{city}.bin"))
        .map(|bytes| FerrySchedule::from_bytes(&bytes, None).expect("ferry schedule"));
    // Only New York has a shed file (web/src/routing/shed-cities.ts).
    let sheds = (city == "nyc")
        .then(|| read(&format!("sheds/{city}/sheds.tsv")))
        .flatten()
        .map(|bytes| ShedHistory::parse(&String::from_utf8_lossy(&bytes)).expect("shed file"));
    let pollen = has_pollen.then(|| {
        let manifest =
            fs::read(repo().join("web/src/tree-cover/manifest.json")).expect("tree-cover manifest");
        let table = PollenTable::from_manifest(&manifest, city)
            .expect("manifest")
            .expect("a pollen table");
        let index = PollenIndex::parse(
            &read(&format!("routing/pollen/{city}/index.json")).expect("pollen index"),
        )
        .expect("pollen index");
        let mut rows = BTreeMap::new();
        for slot in 0..12 {
            if let Some(bytes) = read(&format!("routing/pollen/{city}/{slot}.bin.gz")) {
                rows.insert(slot, gunzip(&bytes).expect("gzip"));
            }
        }
        let feed = read(&format!("pollen/{city}.json")).and_then(|bytes| PollenFeed::parse(&bytes));
        PollenInputs {
            table,
            feed,
            index,
            rows,
        }
    });
    let shade = read(&format!("routing/shade/{city}/bins.json")).map(|bytes| {
        let folder = public(&format!("routing/shade/{city}"));
        ShadeInputs {
            bins: ShadeBins::parse(&bytes).expect("shade bins"),
            load: Box::new(move |index| {
                fs::read(folder.join(format!("{index}.bin")))
                    .map_err(|error| DecodeError::Invalid(format!("shade bin {index}: {error}")))
            }),
        }
    });
    CityFeeds {
        shade,
        transit,
        ferries,
        sheds,
        pollen,
    }
}

pub fn clock(day: &str, local: &str, epoch_ms: i64) -> LocalClock {
    let mut date = day
        .split('-')
        .map(|part| part.parse::<u32>().expect("a date"));
    let mut time = local
        .split(':')
        .map(|part| part.parse::<u32>().expect("a time"));
    let (year, month, day) = (date.next(), date.next(), date.next());
    let (hour, minute) = (time.next(), time.next());
    LocalClock {
        year: year.expect("year") as i32,
        month: month.expect("month"),
        day: day.expect("day"),
        seconds_of_day: hour.expect("hour") * 3600 + minute.expect("minute") * 60,
        epoch_ms,
    }
}

pub fn close(left: f64, right: f64) -> bool {
    left == right || (left - right).abs() <= TOLERANCE * left.abs().max(right.abs())
}

/// The departure's clock from a departures entry of a golden file.
pub fn departure_clock(golden: &Value, departure: &Value) -> LocalClock {
    clock(
        golden["departureDay"].as_str().expect("departure day"),
        departure["local"].as_str().expect("local time"),
        number(&departure["dateMs"]) as i64,
    )
}

/// The city's graph, as the golden script decoded it.
pub fn load_graph(city: &str) -> Graph {
    let version = read_json(&public(&format!("routing/{city}.version.json")));
    let identity = GraphIdentity {
        hash: version["hash"].as_str().unwrap_or_default().to_owned(),
        key_hash: version["keyHash"].as_str().unwrap_or_default().to_owned(),
    };
    let bytes = fs::read(public(&format!("routing/{city}.bin"))).expect("graph");
    Graph::decode(bytes, identity).expect("graph decodes")
}

/// A route's steps as the fixtures code them: the edge, or -(edge + 1) when walked b to a.
pub fn step_codes(route: &RouteResult) -> Vec<i64> {
    route
        .steps
        .iter()
        .map(|step| {
            if step.forward {
                step.edge as i64
            } else {
                -(step.edge as i64 + 1)
            }
        })
        .collect()
}

/// Where a route's steps leave the recorded ones, or None when they agree.
pub fn steps_mismatch(route: &RouteResult, golden: &Value) -> Option<String> {
    let steps = step_codes(route);
    let expected: Vec<i64> = golden
        .as_array()
        .map(|steps| steps.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    if steps == expected {
        None
    } else {
        let diverge = steps
            .iter()
            .zip(&expected)
            .take_while(|(left, right)| left == right)
            .count();
        Some(format!(
            "steps differ at {diverge} of {}/{}",
            steps.len(),
            expected.len()
        ))
    }
}

/// Why a search differs from its golden record (steps, cost and timings), or None when it matches.
pub fn search_mismatch(route: Option<&RouteResult>, golden: &Value) -> Option<String> {
    match (route, golden.is_null()) {
        (None, true) => None,
        (None, false) => Some("no route, the TS found one".to_owned()),
        (Some(_), true) => Some("a route, the TS found none".to_owned()),
        (Some(route), false) => {
            if let Some(reason) = steps_mismatch(route, &golden["steps"]) {
                return Some(format!(
                    "{reason} (cost {} vs {})",
                    route.cost,
                    number(&golden["cost"])
                ));
            }
            [
                ("cost", route.cost),
                ("travelSeconds", route.travel_seconds),
                ("lengthMeters", route.length_meters),
                ("walkMeters", route.walk_meters),
                ("transitSeconds", route.transit_seconds),
            ]
            .into_iter()
            .find(|(name, value)| !close(*value, number(&golden[*name])))
            .map(|(name, value)| format!("{name} {value} vs {}", number(&golden[name])))
        }
    }
}

fn optional_close(value: Option<f64>, golden: &Value) -> bool {
    match value {
        None => golden.is_null(),
        Some(value) => golden.as_f64().is_some_and(|golden| close(value, golden)),
    }
}

/// Why a whole route differs from a `resultRecord` of golden-plans.ts, or None when it matches.
pub fn result_mismatch(route: &RouteResult, golden: &Value) -> Option<String> {
    if let Some(reason) = steps_mismatch(route, &golden["steps"]) {
        return Some(reason);
    }
    let first = route.steps.first().map_or(0.0, |step| step.length_meters);
    let last = route.steps.last().map_or(0.0, |step| step.length_meters);
    let mut checks: Vec<(String, f64, &Value)> = vec![
        ("endMeters[0]".into(), first, &golden["endMeters"][0]),
        ("endMeters[1]".into(), last, &golden["endMeters"][1]),
        (
            "lengthMeters".into(),
            route.length_meters,
            &golden["lengthMeters"],
        ),
        (
            "walkMeters".into(),
            route.walk_meters,
            &golden["walkMeters"],
        ),
        (
            "travelSeconds".into(),
            route.travel_seconds,
            &golden["travelSeconds"],
        ),
        (
            "transitSeconds".into(),
            route.transit_seconds,
            &golden["transitSeconds"],
        ),
        ("familiar".into(), route.familiar, &golden["familiar"]),
        ("sheds".into(), route.sheds, &golden["sheds"]),
        (
            "start.metersFromA".into(),
            route.start.meters_from_a,
            &golden["start"]["metersFromA"],
        ),
        (
            "dest.metersFromA".into(),
            route.dest.meters_from_a,
            &golden["dest"]["metersFromA"],
        ),
        (
            "pricedSeconds.shade".into(),
            route.priced_seconds.shade,
            &golden["pricedSeconds"]["shade"],
        ),
        (
            "pricedSeconds.hill".into(),
            route.priced_seconds.hill,
            &golden["pricedSeconds"]["hill"],
        ),
        (
            "pricedSeconds.familiar".into(),
            route.priced_seconds.familiar,
            &golden["pricedSeconds"]["familiar"],
        ),
    ];
    for factor in Factor::BY_KEY {
        let key = factor.key();
        if let (Some(share), Some(seconds)) =
            (route.factors.get(factor), route.factor_seconds.get(factor))
        {
            checks.push((format!("factors.{key}"), share, &golden["factors"][key]));
            checks.push((
                format!("factorSeconds.{key}"),
                seconds,
                &golden["factorSeconds"][key],
            ));
        }
    }
    let path = &golden["path"];
    let count = route.lats.len();
    if path["count"].as_u64() != Some(count as u64) {
        return Some(format!("path count {count} vs {}", path["count"]));
    }
    let mut sums = [0.0; 4];
    if count > 0 {
        let (first_lat, first_lng) = (route.lats[0], route.lngs[0]);
        for vertex in 0..count {
            let lat = route.lats[vertex] - first_lat;
            let lng = route.lngs[vertex] - first_lng;
            sums[0] += lat;
            sums[1] += lng;
            sums[2] += vertex as f64 * lat;
            sums[3] += vertex as f64 * lng;
        }
        checks.push(("path.first.lat".into(), first_lat, &path["first"][0]));
        checks.push(("path.first.lng".into(), first_lng, &path["first"][1]));
        checks.push((
            "path.last.lat".into(),
            route.lats[count - 1],
            &path["last"][0],
        ));
        checks.push((
            "path.last.lng".into(),
            route.lngs[count - 1],
            &path["last"][1],
        ));
    }
    for (index, sum) in sums.into_iter().enumerate() {
        checks.push((format!("path.sums[{index}]"), sum, &path["sums"][index]));
    }
    if let Some(lats) = path["lats"].as_array() {
        for (vertex, lat) in lats.iter().enumerate() {
            checks.push((format!("path.lats[{vertex}]"), route.lats[vertex], lat));
            checks.push((
                format!("path.lngs[{vertex}]"),
                route.lngs[vertex],
                &path["lngs"][vertex],
            ));
        }
    }
    if let Some((name, value, expected)) = checks.into_iter().find(|(_, value, expected)| {
        !expected
            .as_f64()
            .is_some_and(|expected| close(*value, expected))
    }) {
        return Some(format!("{name} {value} vs {expected}"));
    }
    if route.start.edge as u64 != golden["start"]["edge"].as_u64().unwrap_or(u64::MAX)
        || route.dest.edge as u64 != golden["dest"]["edge"].as_u64().unwrap_or(u64::MAX)
    {
        return Some("end edges differ".to_owned());
    }
    let rides = golden["rides"].as_array().map_or(&[][..], Vec::as_slice);
    if rides.len() != route.rides.len() {
        return Some(format!("{} rides vs {}", route.rides.len(), rides.len()));
    }
    for (index, (ride, expected)) in route.rides.iter().zip(rides).enumerate() {
        let same = ride.route.as_ref().map(|route| route.id.as_str()) == expected["route"].as_str()
            && ride.board_station.as_deref() == expected["boardStation"].as_str()
            && ride.alight_station.as_deref() == expected["alightStation"].as_str()
            && expected["stops"].as_u64() == Some(u64::from(ride.stops))
            && close(ride.wait_seconds, number(&expected["waitSeconds"]))
            && close(ride.ride_seconds, number(&expected["rideSeconds"]))
            && optional_close(ride.departure_seconds, &expected["departureSeconds"]);
        if !same {
            return Some(format!("ride {index}: {ride:?} vs {expected}"));
        }
    }
    let ferries = golden["ferries"].as_array().map_or(&[][..], Vec::as_slice);
    if ferries.len() != route.ferries.len() {
        return Some(format!(
            "{} ferries vs {}",
            route.ferries.len(),
            ferries.len()
        ));
    }
    for (index, (boat, expected)) in route.ferries.iter().zip(ferries).enumerate() {
        let same = boat.route.as_deref() == expected["route"].as_str()
            && close(boat.wait_seconds, number(&expected["waitSeconds"]))
            && close(boat.crossing_seconds, number(&expected["crossingSeconds"]))
            && expected["ridesBefore"].as_u64() == Some(boat.rides_before as u64)
            && expected["hops"].as_u64() == Some(boat.hops as u64)
            && optional_close(boat.departure_seconds, &expected["departureSeconds"]);
        if !same {
            return Some(format!("ferry {index}: {boat:?} vs {expected}"));
        }
    }
    None
}

/// Tallies matches by label and keeps the first few mismatches to print.
#[derive(Default)]
pub struct Tally {
    counts: BTreeMap<String, (usize, usize)>,
    differs: BTreeMap<String, usize>,
    misses: Vec<String>,
}

impl Tally {
    /// Records one comparison under `label`.
    pub fn check(
        &mut self,
        label: &str,
        context: impl FnOnce() -> String,
        outcome: Option<String>,
    ) {
        let entry = self.counts.entry(label.to_owned()).or_default();
        entry.1 += 1;
        match outcome {
            None => entry.0 += 1,
            Some(reason) => self.misses.push(format!("{label} {}: {reason}", context())),
        }
    }

    /// Records one comparison under `label` that passes within tolerance but is not an exact match.
    pub fn differs(&mut self, label: &str) {
        self.counts.entry(label.to_owned()).or_default().1 += 1;
        *self.differs.entry(label.to_owned()).or_default() += 1;
    }

    /// Prints the counts and the first mismatches; returns the labels that missed.
    pub fn report(&self, city: &str) -> Vec<String> {
        for (label, (matched, total)) in &self.counts {
            let differs = self.differs.get(label).copied().unwrap_or(0);
            if differs > 0 {
                eprintln!(
                    "{city} {label}: {matched}/{total} match, {differs} differ within tolerance"
                );
            } else {
                eprintln!("{city} {label}: {matched}/{total} match");
            }
        }
        for line in self.misses.iter().take(20) {
            eprintln!("  {city} {line}");
        }
        self.counts
            .iter()
            .filter(|(label, (matched, total))| {
                matched + self.differs.get(*label).copied().unwrap_or(0) != *total
            })
            .map(|(label, (matched, total))| format!("{city} {label} {matched}/{total}"))
            .collect()
    }
}

/// Every golden trip's snapped ends, checked against the recorded snaps.
pub fn snap_trips(
    city: &str,
    graph: &Graph,
    index: &SnapIndex,
    golden: &Value,
) -> Vec<(Snap, Snap)> {
    let point = |value: &Value| LatLng {
        lat: number(&value["lat"]),
        lng: number(&value["lng"]),
    };
    golden["trips"]
        .as_array()
        .expect("trips")
        .iter()
        .map(|trip| {
            let (mut start, mut dest) = index
                .snap_pair(graph, point(&trip["from"]), point(&trip["to"]))
                .expect("snaps");
            for (snap, recorded) in [(&mut start, &trip["start"]), (&mut dest, &trip["dest"])] {
                assert_eq!(
                    snap.edge as f64,
                    number(&recorded["edge"]),
                    "{city}: snapped edge"
                );
                let meters = number(&recorded["metersFromA"]);
                assert!(
                    close(snap.meters_from_a, meters),
                    "{city}: snapped meters {} vs {meters}",
                    snap.meters_from_a
                );
                // The web snaps in TypeScript, whose cosine may differ from the core's in the last
                // bit; the router is handed the snap the page sent.
                snap.meters_from_a = meters;
            }
            (start, dest)
        })
        .collect()
}
