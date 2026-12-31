//! Trips planned through the store against the web's goldens in
//! shared/fixtures/routes/<region>.cards.json, cancelling, and the NYC timing.
//!
//! A region whose data is not on this machine, or has changed since the fixtures were written, is
//! skipped. A plan whose routes differ from the recorded ones (the core's plans may stray within a
//! tolerance, see the core's golden_plans) counts as differing, and its cards are not compared.
//! Wind plans are left to the core's golden_plans, since their three hours of wind differ and the
//! app's forecasts cannot be set to them here. Each end is set where the web's snap put it along its
//! edge, since the web's cosine may differ from the core's in the last bit.
//!
//! Run in release: `cargo test --release -p scenic-ffi trip -- --nocapture`.

use std::fs;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::*;
use crate::city::CityRouter;
use crate::overlays::Overlays;
use crate::overlays::tests::regions;
use crate::public_store::{PublicStore, public_dir};

const TOLERANCE: f64 = 1e-9;
// As golden-cards.ts digests: a vertex this near the one before is an edge's end landing on its
// last stored point, which the engine's last-bit cosine and hypotenuse decide either way.
const SAME_VERTEX_DEGREES: f64 = 1e-9;
const DEFAULT_TOGGLES: Toggles = Toggles {
    sun: Sun::Neutral,
    hills: Hills::Any,
    ferries: true,
    familiar: None,
};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read_json(path: &str) -> Value {
    let bytes = fs::read(repo().join(path)).unwrap_or_else(|error| panic!("{path}: {error}"));
    serde_json::from_slice(&bytes).expect("JSON")
}

fn stale(fixture: &Value) -> Option<String> {
    for (path, record) in fixture["inputs"].as_object()? {
        let Ok(bytes) = fs::read(public_dir().join(path)) else {
            return Some(format!("{path} is missing"));
        };
        let digest: String = Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if record["sha256"].as_str() != Some(digest.as_str()) {
            return Some(format!("{path} has changed"));
        }
    }
    None
}

fn number(value: &Value) -> f64 {
    value
        .as_f64()
        .unwrap_or_else(|| panic!("{value} is not a number"))
}

fn close(left: f64, right: f64) -> bool {
    (left - right).abs() <= TOLERANCE * left.abs().max(right.abs()).max(1.0)
}

/// Strings and counts exactly, numbers to `TOLERANCE` relative.
fn same(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => close(
            left.as_f64().unwrap_or(f64::NAN),
            right.as_f64().unwrap_or(f64::NAN),
        ),
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| same(left, right))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .all(|(key, value)| right.get(key).is_some_and(|other| same(value, other)))
        }
        _ => left == right,
    }
}

fn point(value: &Value) -> LatLng {
    LatLng {
        lat: number(&value["lat"]),
        lng: number(&value["lng"]),
    }
}

fn step_codes(result: &RouteResult) -> Vec<i64> {
    result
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

/// The route source's features as golden-cards.ts digests them.
fn feature_digests(bytes: &[u8]) -> Value {
    let collection: Value = serde_json::from_slice(bytes).expect("GeoJSON");
    let digests: Vec<Value> = collection["features"]
        .as_array()
        .expect("features")
        .iter()
        .map(|feature| {
            let coordinates = &feature["geometry"]["coordinates"];
            let lines: Vec<&Value> = if feature["geometry"]["type"] == "MultiLineString" {
                coordinates.as_array().expect("lines").iter().collect()
            } else {
                vec![coordinates]
            };
            let (mut vertices, mut sum_lng, mut sum_lat) = (0, 0.0, 0.0);
            for line in &lines {
                let mut previous: Option<(f64, f64)> = None;
                for position in line.as_array().expect("a line") {
                    let (lng, lat) = (number(&position[0]), number(&position[1]));
                    if previous.is_some_and(|(before_lng, before_lat)| {
                        (lng - before_lng).abs() <= SAME_VERTEX_DEGREES
                            && (lat - before_lat).abs() <= SAME_VERTEX_DEGREES
                    }) {
                        continue;
                    }
                    previous = Some((lng, lat));
                    vertices += 1;
                    sum_lng += lng;
                    sum_lat += lat;
                }
            }
            let mut digest = feature["properties"].clone();
            digest["lines"] = json!(lines.len());
            digest["vertices"] = json!(vertices);
            digest["sums"] = json!([sum_lng, sum_lat]);
            digest
        })
        .collect();
    Value::Array(digests)
}

/// The trip markers in the golden's three lists.
fn marker_lists(bytes: &[u8]) -> (Value, Value, Value) {
    let collection: Value = serde_json::from_slice(bytes).expect("GeoJSON");
    let (mut badges, mut stations, mut changes) = (Vec::new(), Vec::new(), Vec::new());
    for feature in collection["features"].as_array().expect("features") {
        let at = &feature["geometry"]["coordinates"];
        let properties = &feature["properties"];
        let (lat, lng) = (at[1].clone(), at[0].clone());
        match properties["kind"].as_str() {
            Some("badge") => badges.push(json!({
                "lat": lat, "lng": lng, "color": properties["color"],
                "label": properties["label"], "opacity": properties["opacity"],
            })),
            Some("station") => {
                stations.push(json!({"lat": lat, "lng": lng, "color": properties["color"]}));
            }
            _ => changes.push(json!({"lat": lat, "lng": lng})),
        }
    }
    (
        Value::Array(badges),
        Value::Array(stations),
        Value::Array(changes),
    )
}

#[derive(Default)]
struct Tally {
    checked: usize,
    differing: usize,
    failures: Vec<String>,
}

impl Tally {
    fn check(&mut self, context: &str, what: &str, actual: &Value, expected: &Value) {
        if !same(actual, expected) {
            self.failures
                .push(format!("{context} {what}: {actual} vs {expected}"));
        }
    }
}

fn check_trip(tally: &mut Tally, context: &str, trip: &Trip, record: &Value, plan: &Value) {
    let routes = trip.results();
    let recorded = plan["routes"].as_array().expect("routes");
    let same_routes = routes.len() == recorded.len()
        && routes
            .iter()
            .zip(recorded)
            .all(|(route, expected)| json!(step_codes(route)) == expected["result"]["steps"]);
    if !same_routes {
        tally.differing += 1;
        return;
    }
    tally.checked += 1;
    let cards = trip.cards(false);
    let colors: Vec<&str> = cards.iter().map(|card| card.color.as_str()).collect();
    tally.check(context, "colors", &json!(colors), &record["colors"]);
    for (index, (card, expected)) in cards
        .iter()
        .zip(record["cards"].as_array().expect("cards"))
        .enumerate()
    {
        tally.check(
            context,
            &format!("card {index} line"),
            &json!(card.line),
            &expected["line"],
        );
        let chips: Vec<Value> = card
            .chips
            .iter()
            .map(|chip| json!({"best": chip.best, "key": chip.key, "percent": chip.percent}))
            .collect();
        tally.check(
            context,
            &format!("card {index} chips"),
            &json!(chips),
            &expected["chips"],
        );
        let parts = &expected["parts"];
        tally.check(
            context,
            &format!("card {index} time"),
            &json!(card.time),
            &parts[0],
        );
        tally.check(
            context,
            &format!("card {index} distance"),
            &json!(card.distance),
            &parts[1],
        );
        let rows = trip.directions(index as u32, false).expect("directions");
        let texts: Vec<&str> = rows.iter().map(|row| row.text.as_str()).collect();
        let expected_texts: Vec<&str> = recorded[index]["directions"]
            .as_array()
            .expect("directions")
            .iter()
            .map(|row| row["text"].as_str().expect("text"))
            .collect();
        tally.check(
            context,
            &format!("card {index} directions"),
            &json!(texts),
            &json!(expected_texts),
        );
    }
    for (key, drawn) in record["drawings"].as_object().expect("drawings") {
        let (theme, chosen) = key.split_once(':').expect("theme:chosen");
        let dark = theme == "dark";
        let chosen = (chosen != "none").then(|| chosen.parse::<u32>().expect("a card"));
        if drawn.is_null() {
            continue;
        }
        let highlighted = chosen.unwrap_or(0);
        let features = trip.route_features(chosen, highlighted, false, dark);
        tally.check(
            context,
            &format!("{key} features"),
            &feature_digests(&features),
            &drawn["features"],
        );
        let (badges, stations, changes) =
            marker_lists(&trip.marker_features(chosen, highlighted, dark));
        tally.check(context, &format!("{key} badges"), &badges, &drawn["badges"]);
        tally.check(
            context,
            &format!("{key} stations"),
            &stations,
            &drawn["stations"],
        );
        tally.check(
            context,
            &format!("{key} changes"),
            &changes,
            &drawn["changes"],
        );
    }
    for sample in record["progress"].as_array().expect("progress") {
        let progress = trip.progress(0, point(&sample["at"])).expect("card 0");
        let maneuvers = trip.maneuvers(0).expect("card 0");
        let actual = progress.map_or(Value::Null, |progress| {
            let found = nav_progress(routes[0], &maneuvers, point(&sample["at"]).into())
                .expect("the same progress");
            json!({
                "currentManeuver": progress.current,
                "nextManeuver": progress.next,
                "distanceToNextMeters": found.distance_to_next_meters,
                "alongMeters": found.along_meters,
            })
        });
        tally.check(context, "progress", &actual, &sample["progress"]);
    }
    if !record["google"].is_null() {
        let google = trip.google_maps_url(0).expect("a link");
        tally.check(context, "google", &json!(google), &record["google"]);
    }
}

struct Region {
    _public: PublicStore,
    router: Arc<CityRouter>,
    golden: Value,
    plans: Value,
    cards: Value,
}

fn open_region(id: &str) -> Option<Region> {
    let all = regions();
    let info = all
        .iter()
        .find(|region| region.id == id)
        .expect("a region")
        .clone();
    let public = PublicStore::open(&format!("trip-{id}"), all.clone())?;
    let routes = |suffix: &str| read_json(&format!("shared/fixtures/routes/{id}{suffix}"));
    let (golden, plans, cards) = (
        routes(".json"),
        routes(".plans.json"),
        routes(".cards.json"),
    );
    if let Some(reason) = stale(&golden)
        .or_else(|| stale(&plans))
        .or_else(|| stale(&cards))
    {
        eprintln!("{id}: skipped, {reason}");
        return None;
    }
    let manifest = fs::read(repo().join("web/src/tree-cover/manifest.json")).expect("manifest");
    let overlays = Arc::new(Overlays::over_store(
        Arc::clone(&public.store),
        all,
        manifest,
    ));
    let router = CityRouter::open(Arc::clone(&public.store), overlays, info, None).ok()?;
    Some(Region {
        _public: public,
        router,
        golden,
        plans,
        cards,
    })
}

fn request(golden: &Value, trip: usize, lens: &str) -> TripRequest {
    let entry = &golden["trips"][trip];
    let departure = golden["departures"]
        .as_array()
        .expect("departures")
        .iter()
        .find(|departure| departure["local"] == entry["departure"])
        .expect("a departure");
    TripRequest {
        start: point(&entry["from"]),
        dest: point(&entry["to"]),
        lens: lens.to_owned(),
        toggles: DEFAULT_TOGGLES,
        epoch_ms: number(&departure["dateMs"]) as i64,
        pollen_off: Vec::new(),
        dark: false,
    }
}

#[test]
fn every_lens_plan_reads_as_the_web_s_cards_drawing_and_progress() {
    let mut failed = Vec::new();
    for id in ["nyc", "sf", "stl", "phl"] {
        let Some(region) = open_region(id) else {
            continue;
        };
        let mut tally = Tally::default();
        for record in region.cards["cards"].as_array().expect("cards") {
            let variant = record["variant"].as_str().expect("variant");
            if record["wind"] == true || variant.contains(':') {
                continue;
            }
            let index = record["trip"].as_u64().expect("trip") as usize;
            let plan = region.plans["plans"]
                .as_array()
                .expect("plans")
                .iter()
                .find(|plan| plan["trip"] == record["trip"] && plan["variant"] == variant)
                .expect("the record's plan");
            let weights =
                lens_weights(variant.to_owned(), DEFAULT_TOGGLES, region.router.factors())
                    .expect("weights");
            let recorded: crate::records::Weights = {
                let core: scenic_core::Weights =
                    serde_json::from_value(region.plans["variants"][variant].clone())
                        .expect("weights");
                core.into()
            };
            assert_eq!(weights, recorded, "{id} {variant} weights");
            let entry = &region.golden["trips"][index];
            let meters = (
                number(&entry["start"]["metersFromA"]),
                number(&entry["dest"]["metersFromA"]),
            );
            let trip = Arc::clone(&region.router)
                .plan_trip_at(request(&region.golden, index, variant), meters)
                .expect("a trip");
            check_trip(
                &mut tally,
                &format!("{id} trip {index} {variant}"),
                &trip,
                record,
                plan,
            );
        }
        eprintln!(
            "{id}: {} plans compared, {} differ from the recorded routes, {} mismatches",
            tally.checked,
            tally.differing,
            tally.failures.len()
        );
        assert!(
            tally.checked > 0,
            "{id}: no plan matched its recorded routes"
        );
        failed.extend(tally.failures);
    }
    assert!(failed.is_empty(), "trips differ:\n{}", failed.join("\n"));
}

/// Hands each preview to the test thread.
struct Previews(Mutex<mpsc::Sender<()>>);

impl PlanListener for Previews {
    fn preview(&self, _line: String, _route_features: Vec<u8>, _bounds: RegionBounds) {
        let _ = self.0.lock().expect("sender").send(());
    }
}

#[test]
fn a_cancelled_plan_stops_within_100_ms_and_the_next_one_plans() {
    let Some(region) = open_region("nyc").or_else(|| open_region("stl")) else {
        return;
    };
    let index = region.golden["trips"]
        .as_array()
        .expect("trips")
        .iter()
        .enumerate()
        .max_by_key(|(_, trip)| trip["straightMeters"].as_u64().unwrap_or(0))
        .map(|(index, _)| index)
        .expect("a trip");
    let ask = request(&region.golden, index, "naturalist");
    let (sender, previews) = mpsc::channel();
    let listener: Arc<dyn PlanListener> = Arc::new(Previews(Mutex::new(sender)));
    let router = Arc::clone(&region.router);
    let (done_sender, done) = mpsc::channel();
    let planning = {
        let ask = ask.clone();
        std::thread::spawn(move || {
            let outcome = router.plan_trip(ask, Some(listener));
            let _ = done_sender.send(Instant::now());
            outcome.map(|_| ())
        })
    };
    previews
        .recv_timeout(Duration::from_secs(120))
        .expect("a preview");
    let cancelled = Instant::now();
    region.router.cancel_plans();
    let returned = done
        .recv_timeout(Duration::from_secs(10))
        .expect("an answer");
    let outcome = planning.join().expect("the plan thread");
    let waited = returned.saturating_duration_since(cancelled);
    eprintln!("cancel answered in {waited:?}");
    assert_eq!(outcome, Err(ScenicError::Cancelled));
    assert!(
        waited < Duration::from_millis(100),
        "cancel took {waited:?}"
    );
    let trip = Arc::clone(&region.router)
        .plan_trip(ask, None)
        .expect("the next plan");
    assert!(!trip.cards(false).is_empty());
}

#[test]
fn an_end_outside_the_region_is_refused_before_any_search() {
    let Some(region) = open_region("stl") else {
        return;
    };
    let mut ask = request(&region.golden, 0, "naturalist");
    ask.dest = LatLng { lat: 0.0, lng: 0.0 };
    assert_eq!(
        Arc::clone(&region.router).plan_trip(ask, None).err(),
        Some(ScenicError::OutsideRegion {
            end: crate::error::TripEnd::Destination
        })
    );
}

#[test]
fn the_wind_is_read_at_the_start_snapped_to_the_street() {
    let Some(region) = open_region("sf") else {
        return;
    };
    let mut ask = request(&region.golden, 0, "naturalist");
    // Off the street by about 50 m, so the snap moves it.
    ask.start.lat += 0.0005;
    let trip = Arc::clone(&region.router)
        .plan_trip(ask.clone(), None)
        .expect("a trip");
    let point = trip.wind_point();
    let moved = engine::haversine_meters(ask.start.lat, ask.start.lng, point.lat, point.lng);
    assert!(
        moved > 0.0 && moved < 200.0,
        "the snap moved the start {moved} m"
    );
    assert!(trip.winds().is_empty(), "the naturalist prices no pollen");
    ask.lens = "pollen".to_owned();
    let trip = Arc::clone(&region.router)
        .plan_trip(ask, None)
        .expect("a pollen trip");
    assert_eq!(trip.winds().len(), 3, "the departure hour and the next two");
}

#[test]
fn prints_the_nyc_plan_timing_cold_and_warm() {
    let started = Instant::now();
    let Some(region) = open_region("nyc") else {
        return;
    };
    let opened = started.elapsed();
    let record = &region.cards["cards"][0];
    let index = record["trip"].as_u64().expect("trip") as usize;
    let lens = record["variant"].as_str().expect("variant");
    let ask = request(&region.golden, index, lens);
    let cold = Instant::now();
    Arc::clone(&region.router)
        .plan_trip(ask.clone(), None)
        .expect("a trip");
    let cold = cold.elapsed();
    let warm = Instant::now();
    Arc::clone(&region.router)
        .plan_trip(ask, None)
        .expect("a trip");
    let warm = warm.elapsed();
    eprintln!("nyc trip {index} {lens}: open {opened:?}, plan cold {cold:?}, warm {warm:?}");
}
