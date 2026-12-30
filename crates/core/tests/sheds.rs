//! The day's scaffolding lines against the web's for the same graph and shed file: run by hand,
//! as they need the deployed graph. Write the web's under Node, whose math is Chrome's (Bun's
//! cosine and hypot round differently), from web/:
//! `bun build scripts/sheds-geojson.ts --target=node --outfile=<tool.mjs>` and
//! `node <tool.mjs> nyc <YYYY-MM-DD> <out.json>`, then
//! `SHEDS_DATE=<YYYY-MM-DD> SHEDS_GEOJSON=<out.json> cargo test -p scenic-core --test sheds --
//! --ignored`, with PUBLIC naming the data (default web/public).

use std::path::PathBuf;

use scenic_core::{Graph, GraphIdentity, LocalClock, ShedHistory, shed_day_of};
use serde_json::Value;

// Coordinates agree to this share of their size.
const RELATIVE: f64 = 1e-9;

fn public() -> PathBuf {
    std::env::var("PUBLIC").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../web/public"),
        PathBuf::from,
    )
}

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name}"))
}

fn read_json(path: &str) -> Value {
    serde_json::from_slice(&std::fs::read(path).expect("the web's file")).expect("JSON")
}

// The deployed New York graph and shed file, and the shed day of SHEDS_DATE.
fn inputs() -> (Graph, ShedHistory, i64) {
    let public = public();
    let version = read_json(
        public
            .join("routing/nyc.version.json")
            .to_str()
            .expect("a path"),
    );
    let field = |key: &str| version[key].as_str().expect("an identity").to_owned();
    let graph = Graph::decode(
        std::fs::read(public.join("routing/nyc.bin")).expect("the graph"),
        GraphIdentity {
            hash: field("hash"),
            key_hash: field("keyHash"),
        },
    )
    .expect("a graph");
    let text = std::fs::read_to_string(public.join("sheds/nyc/sheds.tsv")).expect("the sheds");
    let history = ShedHistory::parse(&text).expect("a shed file");
    let date = env("SHEDS_DATE");
    let parts: Vec<u32> = date
        .split('-')
        .map(|part| part.parse().expect("a date"))
        .collect();
    let clock = LocalClock {
        year: parts[0] as i32,
        month: parts[1],
        day: parts[2],
        seconds_of_day: 0,
        epoch_ms: 0,
    };
    (graph, history, shed_day_of(&clock))
}

fn close(ours: f64, theirs: f64) -> bool {
    (ours - theirs).abs() <= RELATIVE * theirs.abs().max(1.0)
}

fn numbers(value: &Value) -> Vec<f64> {
    match value {
        Value::Array(items) => items.iter().flat_map(numbers).collect(),
        Value::Number(number) => vec![number.as_f64().expect("a number")],
        _ => Vec::new(),
    }
}

#[test]
#[ignore = "needs the deployed graph and the web's GeoJSON"]
fn the_days_sheds_match_the_web() {
    let (graph, history, day) = inputs();
    let ours = scenic_core::shed_strokes_geojson(&graph, &history, day).expect("sheds that day");
    let theirs = read_json(&env("SHEDS_GEOJSON"));
    let (ours, theirs) = (
        ours["features"].as_array().expect("features"),
        theirs["features"].as_array().expect("features"),
    );
    assert_eq!(ours.len(), theirs.len(), "features");
    let mut worst: f64 = 0.0;
    for (index, (ours, theirs)) in ours.iter().zip(theirs).enumerate() {
        assert_eq!(ours["properties"], theirs["properties"], "feature {index}");
        assert_eq!(
            ours["geometry"]["type"], theirs["geometry"]["type"],
            "feature {index}"
        );
        let (ours, theirs) = (
            numbers(&ours["geometry"]["coordinates"]),
            numbers(&theirs["geometry"]["coordinates"]),
        );
        assert_eq!(ours.len(), theirs.len(), "feature {index}: coordinates");
        for (&ours, &theirs) in ours.iter().zip(&theirs) {
            worst = worst.max((ours - theirs).abs() / theirs.abs().max(1.0));
            assert!(close(ours, theirs), "feature {index}: {ours} vs {theirs}");
        }
    }
    println!("{} features, worst relative gap {worst:e}", ours.len());
}
