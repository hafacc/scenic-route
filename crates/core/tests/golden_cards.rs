//! The pure half of the lens screen's goldens, from shared/fixtures/routes/<city>.cards.json: each
//! recorded plan's card colors, lines, parts and chips, and its first card's Google link, rebuilt
//! from what the plan fixtures hold. The drawings and progress, which need the graph, are replayed
//! by the ffi crate through a whole trip.

mod common;

use common::{CITIES, number, read_json, repo};
use scenic_core::cards::{
    CardChip, CardRank, CardShares, CardSummary, FerrySummary, LinePart, RideSummary, SummaryOrder,
    card_chips, card_colors, card_line, summary_parts,
};
use scenic_core::lens::lens_by_id;
use scenic_core::{
    Factor, LatLng, Waypoint, Weights, google_maps_transit_url, google_maps_walking_url,
};
use serde_json::{Value, json};

fn summary_of(record: &Value) -> CardSummary {
    CardSummary {
        travel_seconds: number(&record["travelSeconds"]),
        walk_meters: number(&record["walkMeters"]),
        ferries: record["ferries"]
            .as_array()
            .expect("ferries")
            .iter()
            .map(|ferry| FerrySummary {
                seconds: number(&ferry["seconds"]),
                rides_before: ferry["ridesBefore"].as_u64().expect("ridesBefore") as usize,
            })
            .collect(),
        rides: record["rides"]
            .as_array()
            .expect("rides")
            .iter()
            .map(|ride| RideSummary {
                short_name: ride["shortName"].as_str().expect("shortName").to_owned(),
                color: ride["color"].as_str().expect("color").to_owned(),
                text_color: ride["textColor"].as_str().expect("textColor").to_owned(),
                seconds: number(&ride["seconds"]),
            })
            .collect(),
    }
}

fn ride_json(ride: &RideSummary) -> Value {
    json!({
        "color": ride.color,
        "seconds": ride.seconds,
        "shortName": ride.short_name,
        "textColor": ride.text_color,
    })
}

fn part_json(part: &LinePart) -> Value {
    match part {
        LinePart::Text(text) => json!(text),
        LinePart::Rides { minutes, rides } => json!({
            "kind": "rides",
            "minutes": minutes,
            "rides": rides.iter().map(ride_json).collect::<Vec<_>>(),
        }),
        LinePart::Ferry { minutes } => json!({"kind": "ferry", "minutes": minutes}),
    }
}

fn chip_json(chip: &CardChip) -> Value {
    json!({"best": chip.best, "key": chip.key.key(), "percent": chip.percent})
}

// Integers in the fixture parse as u64 and the core's as f64; compare as numbers.
fn same(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => left.as_f64() == right.as_f64(),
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

/// The plan a cards record was written from.
fn plan_of<'a>(plans: &'a Value, record: &Value) -> &'a Value {
    let section = if record["wind"] == true {
        "windPlans"
    } else {
        "plans"
    };
    plans[section]
        .as_array()
        .expect("plans")
        .iter()
        .find(|plan| {
            plan["trip"] == record["trip"]
                && (record["wind"] == true && plan["repeat"] == record["repeat"]
                    || record["wind"] != true && plan["variant"] == record["variant"])
        })
        .expect("the record's plan")
}

fn check_record(record: &Value, plan: &Value, weights: &Weights, trip: &Value) -> Vec<String> {
    let mut failures = Vec::new();
    let lens = lens_by_id(record["lens"].as_str().expect("lens")).expect("a known lens");
    let routes = plan["routes"].as_array().expect("routes");
    let ranks: Vec<CardRank> = routes
        .iter()
        .map(|route| CardRank {
            scenic_score: number(&route["scenicScore"]),
            color_factor: route["colorFactor"].as_str().and_then(Factor::from_key),
        })
        .collect();
    let colors = card_colors(lens, &ranks);
    if json!(colors) != record["colors"] {
        failures.push(format!("colors {colors:?} vs {}", record["colors"]));
    }
    let cards = record["cards"].as_array().expect("cards");
    let shares: Vec<CardShares> = cards
        .iter()
        .map(|card| serde_json::from_value(card["shares"].clone()).expect("shares"))
        .collect();
    let chips = card_chips(weights, &shares);
    for (index, card) in cards.iter().enumerate() {
        let summary = summary_of(&card["summary"]);
        let parts: Vec<Value> = summary_parts(&summary, SummaryOrder::Time)
            .iter()
            .map(part_json)
            .collect();
        if !same(&json!(parts), &card["parts"]) {
            failures.push(format!("card {index} parts {parts:?} vs {}", card["parts"]));
        }
        let line = card_line(&summary, SummaryOrder::Time);
        if json!(line) != card["line"] {
            failures.push(format!("card {index} line {line} vs {}", card["line"]));
        }
        let chips: Vec<Value> = chips[index].iter().map(chip_json).collect();
        if !same(&json!(chips), &card["chips"]) {
            failures.push(format!("card {index} chips {chips:?} vs {}", card["chips"]));
        }
    }
    if let (Some(first), Some(card)) = (routes.first(), cards.first()) {
        let (from, to) = (point(&trip["from"]), point(&trip["to"]));
        let rides = !card["summary"]["rides"]
            .as_array()
            .expect("rides")
            .is_empty();
        let google = if rides {
            google_maps_transit_url(from, to)
        } else {
            let waypoints: Vec<Waypoint> = first["waypoints"]["waypoints"]
                .as_array()
                .expect("waypoints")
                .iter()
                .map(|waypoint| Waypoint {
                    lat: number(&waypoint["lat"]),
                    lng: number(&waypoint["lng"]),
                })
                .collect();
            google_maps_walking_url(from, to, &waypoints)
        };
        if json!(google) != record["google"] {
            failures.push(format!("google {google} vs {}", record["google"]));
        }
    }
    failures
}

#[test]
fn every_recorded_plan_reads_as_the_web_s_cards() {
    let mut failed = Vec::new();
    for city in CITIES {
        let routes = repo().join("shared/fixtures/routes");
        let cards = read_json(&routes.join(format!("{city}.cards.json")));
        let plans = read_json(&routes.join(format!("{city}.plans.json")));
        let golden = read_json(&routes.join(format!("{city}.json")));
        let records = cards["cards"].as_array().expect("cards");
        assert!(!records.is_empty(), "{city}: no cards recorded");
        for record in records {
            let plan = plan_of(&plans, record);
            let variant = if record["wind"] == true {
                "pollen"
            } else {
                record["variant"].as_str().expect("variant")
            };
            let weights: Weights =
                serde_json::from_value(plans["variants"][variant].clone()).expect("weights");
            let index = record["trip"].as_u64().expect("trip") as usize;
            let trip = &golden["trips"][index];
            for failure in check_record(record, plan, &weights, trip) {
                failed.push(format!("{city} trip {index} {variant}: {failure}"));
            }
        }
        eprintln!("{city}: {} plans' cards checked", records.len());
    }
    assert!(failed.is_empty(), "cards differ:\n{}", failed.join("\n"));
}
