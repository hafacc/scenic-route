//! The directions recorded with every plan in shared/fixtures/routes/<city>.plans.json: each route is
//! rebuilt from its recorded steps under the plan's departure and variant, checked against the
//! recorded result, then its directions (with the landmarks and art it passes) are compared field by
//! field. A city whose local files are missing or changed since the fixtures were written is skipped.
//!
//! Run in release: `cargo test --release -p scenic-core --test golden_directions -- --nocapture`.

mod common;

use std::collections::HashMap;
use std::fs;

use common::{
    CITIES, Tally, city_config, close, departure_clock, feeds, load_graph, number, public,
    read_json, repo, result_mismatch, snap_trips, stale_input,
};
use scenic_core::{
    DirectionsOptions, FamiliarField, LocalClock, Maneuver, PoiKind, PoiSet, PoiSource, Router,
    Snap, SnapIndex, WalkRecord, Weights, build_directions, passed_pois,
};
use serde_json::{Value, json};

// As components/shell-helpers.ts sets them for the directions panel.
const LANDMARK_PASS_METERS: f64 = 40.0;
const ART_PASS_METERS: f64 = 40.0;

/// A maneuver in the shape `buildDirections` returns it, optional fields left out when unset.
fn maneuver_json(maneuver: &Maneuver) -> Value {
    let mut record = json!({
        "kind": maneuver.kind.word(),
        "text": maneuver.text,
        "name": maneuver.name,
        "side": maneuver.side.map(|side| side.word()),
        "turn": maneuver.turn.map(|turn| turn.word()),
        "lengthMeters": maneuver.length_meters,
        "startMeters": maneuver.start_meters,
        "stepRange": [maneuver.step_range.0, maneuver.step_range.1],
        "at": { "lat": maneuver.at.lat, "lng": maneuver.at.lng },
    });
    let fields = record.as_object_mut().expect("an object");
    if let Some(seconds) = maneuver.duration_seconds {
        fields.insert("durationSeconds".into(), json!(seconds));
    }
    if let Some(stops) = maneuver.stops {
        fields.insert("stops".into(), json!(stops));
    }
    if let Some(ride) = &maneuver.ride {
        fields.insert(
            "ride".into(),
            json!({
                "shortName": ride.short_name,
                "color": ride.color,
                "textColor": ride.text_color,
            }),
        );
    }
    if let Some(station) = maneuver.station {
        fields.insert("station".into(), json!(station.word()));
    }
    if let Some(door) = maneuver.door {
        fields.insert("door".into(), json!(door.word()));
    }
    if let Some(seconds) = maneuver.departure_seconds {
        fields.insert("departureSeconds".into(), json!(seconds));
    }
    record
}

/// Where two JSON values first differ: strings, integers and shapes exactly, floats within tolerance.
fn json_mismatch(path: &str, actual: &Value, expected: &Value) -> Option<String> {
    match (actual, expected) {
        (Value::Object(actual), Value::Object(expected)) => {
            let mut keys: Vec<&String> = actual.keys().chain(expected.keys()).collect();
            keys.sort();
            keys.dedup();
            keys.into_iter().find_map(|key| {
                let inner = format!("{path}.{key}");
                match (actual.get(key), expected.get(key)) {
                    (Some(left), Some(right)) => json_mismatch(&inner, left, right),
                    (Some(left), None) => Some(format!("{inner}: {left} vs absent")),
                    (None, Some(right)) => Some(format!("{inner}: absent vs {right}")),
                    (None, None) => None,
                }
            })
        }
        (Value::Array(actual), Value::Array(expected)) => {
            if actual.len() == expected.len() {
                actual
                    .iter()
                    .zip(expected)
                    .enumerate()
                    .find_map(|(index, (left, right))| {
                        json_mismatch(&format!("{path}[{index}]"), left, right)
                    })
            } else {
                Some(format!(
                    "{path}: {} entries vs {}",
                    actual.len(),
                    expected.len()
                ))
            }
        }
        (Value::Number(left), Value::Number(right)) => {
            let same = match (left.as_f64(), right.as_f64()) {
                (Some(left), Some(right)) if right.fract() == 0.0 && left.fract() == 0.0 => {
                    left == right
                }
                (Some(left), Some(right)) => close(left, right),
                _ => false,
            };
            (!same).then(|| format!("{path}: {left} vs {right}"))
        }
        _ => (actual != expected).then(|| format!("{path}: {actual} vs {expected}")),
    }
}

/// A city loaded for the directions checks.
struct City {
    plans: Value,
    router: Router,
    snaps: Vec<(Snap, Snap)>,
    // Per trip, its departure's clock and that departure's epoch ms.
    clocks: Vec<(LocalClock, f64)>,
    landmarks: PoiSet,
    art: PoiSet,
}

impl City {
    fn load(city: &str) -> Option<Self> {
        if !public(&format!("routing/{city}.bin")).exists() {
            eprintln!("{city}: skipped, web/public/routing/{city}.bin is not on this machine");
            return None;
        }
        let golden = read_json(&repo().join(format!("shared/fixtures/routes/{city}.json")));
        let plans = read_json(&repo().join(format!("shared/fixtures/routes/{city}.plans.json")));
        if let Some(reason) = stale_input(&golden).or_else(|| stale_input(&plans)) {
            eprintln!("{city}: skipped, {reason}; rerun `cd web && bun run golden-routes`");
            return None;
        }
        let graph = load_graph(city);
        let index = SnapIndex::build(&graph);
        let snaps = snap_trips(city, &graph, &index, &golden);
        let departures = golden["departures"].as_array().expect("departures");
        let clocks = golden["trips"]
            .as_array()
            .expect("trips")
            .iter()
            .map(|trip| {
                let departure = departures
                    .iter()
                    .find(|departure| departure["local"] == trip["departure"])
                    .expect("a departure");
                (
                    departure_clock(&golden, departure),
                    number(&departure["dateMs"]),
                )
            })
            .collect();
        let poi_set = |folder: &str, kind: PoiKind| {
            let bytes = fs::read(public(&format!("{folder}/{city}.bin"))).expect("a point blob");
            PoiSet::decode(&bytes, kind.magic()).expect("a point blob decodes")
        };
        let landmarks = poi_set("landmarks", PoiKind::Landmark);
        let art = poi_set("art", PoiKind::Art);
        let (config, has_pollen) = city_config(city);
        let router = Router::new(graph, config, feeds(city, has_pollen));
        Some(Self {
            plans,
            router,
            snaps,
            clocks,
            landmarks,
            art,
        })
    }

    fn weights(&self, variant: &str) -> Weights {
        serde_json::from_value(self.plans["variants"][variant].clone()).expect("weights")
    }

    fn familiar_field(&self) -> Option<FamiliarField> {
        let familiar = &self.plans["familiar"];
        let records: HashMap<u64, WalkRecord> = familiar["records"]
            .as_array()
            .expect("records")
            .iter()
            .map(|record| {
                (
                    number(&record[0]) as u64,
                    WalkRecord {
                        weight: number(&record[1]),
                        at: number(&record[2]),
                    },
                )
            })
            .collect();
        FamiliarField::build(self.router.graph(), &records, number(&familiar["now"]))
    }

    /// Prepares the router as the plan was, then checks each of its routes and their directions.
    fn check_plan(
        &mut self,
        tally: &mut Tally,
        section: &str,
        plan: &Value,
        variant: &str,
        clock: &LocalClock,
    ) {
        let trip = plan["trip"].as_u64().expect("trip") as usize;
        let weights = self.weights(variant);
        let report = self.router.prepare(clock, &weights);
        assert!(report.shade.is_none(), "{variant}: {report:?}");
        self.router.set_pollen_wind(None);
        let (start, dest) = self.snaps[trip];
        let sources = [
            PoiSource {
                kind: PoiKind::Landmark,
                set: &self.landmarks,
                threshold_meters: LANDMARK_PASS_METERS,
            },
            PoiSource {
                kind: PoiKind::Art,
                set: &self.art,
                threshold_meters: ART_PASS_METERS,
            },
        ];
        for (index, route) in plan["routes"]
            .as_array()
            .expect("routes")
            .iter()
            .enumerate()
        {
            let context = || format!("trip {trip} {variant} route {index}");
            let codes: Vec<i64> = route["result"]["steps"]
                .as_array()
                .expect("steps")
                .iter()
                .map(|code| code.as_i64().expect("a step code"))
                .collect();
            let Some(result) = self.router.rebuild(&start, &dest, &codes) else {
                tally.check(
                    &format!("{section} rebuilt"),
                    context,
                    Some("the steps don't chain".to_owned()),
                );
                continue;
            };
            let mut recorded = route["result"].clone();
            if section == "windPlans" {
                // The leaned plan priced pollen with the wind's rows, which aren't installed here.
                recorded["factors"]["pollen"] = json!(result.factors.pollen);
                recorded["factorSeconds"]["pollen"] = json!(result.factor_seconds.pollen);
            }
            tally.check(
                &format!("{section} rebuilt"),
                context,
                result_mismatch(&result, &recorded),
            );
            let passed = passed_pois(self.router.graph(), &result, &sources);
            let maneuvers = build_directions(
                self.router.graph(),
                &result,
                DirectionsOptions {
                    collapse_linear_crossings: true,
                    passed: &passed,
                },
            );
            let actual = Value::Array(maneuvers.iter().map(maneuver_json).collect());
            tally.check(
                &format!("{section} directions"),
                context,
                json_mismatch("directions", &actual, &route["directions"]),
            );
        }
    }
}

#[test]
fn reproduces_the_golden_directions() {
    let mut failed = Vec::new();
    for city in CITIES {
        let Some(mut loaded) = City::load(city) else {
            continue;
        };
        let mut tally = Tally::default();
        let field = loaded.familiar_field();
        for plan in loaded.plans["plans"].as_array().expect("plans").clone() {
            let trip = plan["trip"].as_u64().expect("trip") as usize;
            let variant = plan["variant"].as_str().expect("variant");
            let familiar = loaded.weights(variant).familiar != 0.0;
            loaded
                .router
                .set_familiar(if familiar { field.clone() } else { None });
            let (clock, _) = loaded.clocks[trip];
            loaded.check_plan(&mut tally, "plans", &plan, variant, &clock);
        }
        loaded.router.set_familiar(None);
        for plan in loaded.plans["windPlans"]
            .as_array()
            .expect("windPlans")
            .clone()
        {
            let trip = plan["trip"].as_u64().expect("trip") as usize;
            // A repeat departs a minute after the trip's own departure.
            let (mut clock, departure_ms) = loaded.clocks[trip];
            let date_ms = number(&plan["dateMs"]);
            clock.seconds_of_day += ((date_ms - departure_ms) / 1000.0) as u32;
            clock.epoch_ms = date_ms as i64;
            loaded.check_plan(&mut tally, "windPlans", &plan, "pollen", &clock);
        }
        failed.extend(tally.report(city));
    }
    assert!(
        failed.is_empty(),
        "golden directions differ: {}",
        failed.join(", ")
    );
}
