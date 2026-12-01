//! The walk matcher, history, joins and glow against the web's own answers on the same
//! graphs and fixes (`shared/fixtures/walks.json`, written by web/scripts/export-walks.ts).

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::Value;

use crate::familiar::{
    FAMILIAR_REACH, FORGOTTEN_WEIGHT, FamiliarField, WALK_HALF_LIFE_MS, WalkRecord, familiar_byte,
    record_walk,
};
use crate::graph::Graph;
use crate::snap::SnapIndex;
use crate::test_graph::{self, EdgeSpec, GraphSpec, NodeSpec};
use crate::walk_gaps::{
    FILL_AFTER_MS, MAX_GAP_MS, MIN_GAP_METERS_PER_SECOND, PLAUSIBLE_DETOUR, WalkGaps, crossed,
};
use crate::walk_heat::{HEAT_TILE_SIZE, heat_alpha, heat_lines};
use crate::walk_joins::join_walks;
use crate::walk_tracker::{
    COVER_SHARE, MATCH_METERS, MAX_ACCURACY_METERS, MAX_WALK_METERS_PER_SECOND, MIN_COVER_METERS,
    PASS_MS, WalkFix, WalkTracker,
};

fn fixture() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../shared/fixtures/walks.json"
    );
    serde_json::from_slice(&std::fs::read(path).expect("walks.json")).expect("JSON")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FixtureEdge {
    a: u32,
    b: u32,
    kind: String,
    side: Option<String>,
    source_id: u32,
    ordinal: u8,
    length_meters: f32,
    key: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FixtureGraph {
    scale: f64,
    origin_lat: f64,
    origin_lng: f64,
    nodes: Vec<[i32; 2]>,
    edges: Vec<FixtureEdge>,
}

#[derive(Deserialize)]
struct FixtureFix {
    lat: f64,
    lng: f64,
    accuracy: f64,
    speed: Option<f64>,
    at: f64,
}

impl From<&FixtureFix> for WalkFix {
    fn from(fix: &FixtureFix) -> Self {
        Self {
            lat: fix.lat,
            lng: fix.lng,
            accuracy: fix.accuracy,
            speed: fix.speed,
            at: fix.at,
        }
    }
}

const KINDS: [&str; 8] = [
    "sidewalk", "crossing", "link", "path", "ferry", "access", "board", "ride",
];
const SIDES: [&str; 4] = ["north", "east", "south", "west"];

// The graph edge for edge as the web built it, straight between its two nodes; checks the keys.
fn graph(fixture: &Value, name: &str) -> Graph {
    let described: FixtureGraph =
        serde_json::from_value(fixture["graphs"][name].clone()).expect("a graph");
    let nodes = &described.nodes;
    let graph = test_graph::build(&GraphSpec {
        origin_lng: described.origin_lng,
        origin_lat: described.origin_lat,
        scale: described.scale,
        nodes: nodes
            .iter()
            .map(|&[qx, qy]| NodeSpec {
                qx,
                qy,
                component: 0,
            })
            .collect(),
        edges: described
            .edges
            .iter()
            .map(|edge| EdgeSpec {
                a: edge.a,
                b: edge.b,
                kind: KINDS
                    .iter()
                    .position(|kind| *kind == edge.kind)
                    .expect("a kind") as u8,
                side: edge.side.as_deref().map_or(0, |side| {
                    SIDES
                        .iter()
                        .position(|known| *known == side)
                        .expect("a side") as u8
                        + 1
                }),
                length: edge.length_meters,
                geometry: Some(vec![
                    (nodes[edge.a as usize][0], nodes[edge.a as usize][1]),
                    (nodes[edge.b as usize][0], nodes[edge.b as usize][1]),
                ]),
                source_id: edge.source_id,
                ordinal: edge.ordinal,
                ..EdgeSpec::default()
            })
            .collect(),
        ..GraphSpec::default()
    });
    for (index, edge) in described.edges.iter().enumerate() {
        let key = graph.durable_key(index).map_or(-1, |key| key as i64);
        assert_eq!(key, edge.key, "{name} edge {index}'s key");
    }
    graph
}

fn keys(value: &Value) -> Vec<u64> {
    serde_json::from_value(value.clone()).expect("keys")
}

#[test]
fn the_constants_are_the_webs() {
    let constants = &fixture()["constants"];
    let tracker = &constants["tracker"];
    assert_eq!(tracker["COVER_SHARE"], COVER_SHARE);
    assert_eq!(tracker["MATCH_METERS"], MATCH_METERS);
    assert_eq!(tracker["MAX_ACCURACY_METERS"], MAX_ACCURACY_METERS);
    assert_eq!(
        tracker["MAX_WALK_METERS_PER_SECOND"],
        MAX_WALK_METERS_PER_SECOND
    );
    assert_eq!(tracker["MIN_COVER_METERS"], MIN_COVER_METERS);
    assert_eq!(tracker["PASS_MS"], PASS_MS);
    let gap = &constants["gap"];
    assert_eq!(gap["FILL_AFTER_MS"], FILL_AFTER_MS);
    assert_eq!(gap["MAX_GAP_MS"], MAX_GAP_MS);
    assert_eq!(gap["MIN_GAP_METERS_PER_SECOND"], MIN_GAP_METERS_PER_SECOND);
    assert_eq!(gap["PLAUSIBLE_DETOUR"], PLAUSIBLE_DETOUR);
    let familiar = &constants["familiar"];
    assert_eq!(familiar["FAMILIAR_REACH"], FAMILIAR_REACH);
    assert_eq!(familiar["FORGOTTEN_WEIGHT"], FORGOTTEN_WEIGHT);
    assert_eq!(familiar["WALK_HALF_LIFE_MS"], WALK_HALF_LIFE_MS);
}

#[test]
fn every_walk_counts_the_streets_the_web_counts() {
    let fixture = fixture();
    for walk in fixture["walks"].as_array().expect("walks") {
        let name = walk["name"].as_str().expect("a name");
        let graph = graph(&fixture, walk["graph"].as_str().expect("a graph"));
        let index = SnapIndex::build(&graph);
        let mut tracker = WalkTracker::default();
        let mut gaps = WalkGaps::default();
        for (step, expected) in walk["steps"].as_array().expect("steps").iter().enumerate() {
            let fix: FixtureFix = serde_json::from_value(expected["fix"].clone()).expect("a fix");
            let fix = WalkFix::from(&fix);
            let tracked = tracker.observe(&fix, &graph, &index);
            let gap = gaps.observe(&fix, &graph, &index);
            let filled = tracker.fresh(&gap, fix.at);
            assert_eq!(tracked, keys(&expected["tracked"]), "{name}, step {step}");
            assert_eq!(gap, keys(&expected["gap"]), "{name}, step {step}");
            assert_eq!(filled, keys(&expected["filled"]), "{name}, step {step}");
        }
    }
}

#[test]
fn every_gap_fills_the_streets_the_web_fills() {
    let fixture = fixture();
    for case in fixture["gaps"].as_array().expect("gaps") {
        let name = case["name"].as_str().expect("a name");
        let graph = graph(&fixture, case["graph"].as_str().expect("a graph"));
        let index = SnapIndex::build(&graph);
        let fix = |key: &str| -> WalkFix {
            WalkFix::from(&serde_json::from_value::<FixtureFix>(case[key].clone()).expect("a fix"))
        };
        let mut filled = crossed(&graph, &index, &fix("from"), &fix("to"));
        filled.sort_unstable();
        assert_eq!(filled, keys(&case["keys"]), "{name}");
    }
}

#[test]
fn familiarity_and_its_decay_are_the_webs() {
    let familiar = &fixture()["familiar"];
    for case in familiar["bytes"].as_array().expect("bytes") {
        let weight = case["weight"].as_f64().expect("a weight");
        assert_eq!(
            u64::from(familiar_byte(weight)),
            case["byte"].as_u64().expect("a byte"),
            "{weight}"
        );
    }
    for case in familiar["decay"].as_array().expect("decay") {
        let days = case["days"].as_f64().expect("days");
        let record = WalkRecord {
            weight: 1.0,
            at: 0.0,
        };
        assert_eq!(
            record.decayed(days * 24.0 * 60.0 * 60.0 * 1000.0),
            case["weight"].as_f64().expect("a weight"),
            "{days} days"
        );
    }
}

#[test]
fn every_sighting_is_kept_as_the_webs_history_keeps_it() {
    for case in fixture()["history"].as_array().expect("history") {
        let name = case["name"].as_str().expect("a name");
        let writes: Vec<(u64, f64)> =
            serde_json::from_value(case["writes"].clone()).expect("writes");
        let mut records = HashMap::new();
        for (key, at) in writes {
            record_walk(&mut records, key, at);
        }
        let mut kept: Vec<(u64, f64, f64)> = records
            .into_iter()
            .map(|(key, record)| (key, record.weight, record.at))
            .collect();
        kept.sort_by_key(|&(key, _, _)| key);
        let expected: Vec<(u64, f64, f64)> =
            serde_json::from_value(case["records"].clone()).expect("records");
        assert_eq!(kept, expected, "{name}");
    }
}

// The walk graph and the familiarity its glow is drawn from.
fn walked(fixture: &Value) -> (Graph, FamiliarField) {
    let heat = &fixture["heat"];
    let graph = graph(fixture, heat["graph"].as_str().expect("a graph"));
    let records: Vec<(u64, f64, f64)> =
        serde_json::from_value(heat["records"].clone()).expect("records");
    let records: HashMap<u64, WalkRecord> = records
        .into_iter()
        .map(|(key, weight, at)| (key, WalkRecord { weight, at }))
        .collect();
    let now = heat["now"].as_f64().expect("now");
    let field = FamiliarField::build(&graph, &records, now).expect("a field");
    (graph, field)
}

#[test]
fn the_heat_is_the_webs() {
    let fixture = fixture();
    let (graph, field) = walked(&fixture);
    let heat = &fixture["heat"];
    let bytes: Vec<u8> = serde_json::from_value(heat["bytes"].clone()).expect("bytes");
    let built: Vec<u8> = (0..graph.edge_count())
        .map(|edge| field.byte(edge))
        .collect();
    assert_eq!(built, bytes);
    let lines = heat_lines(&graph, &field);
    let drawn: Vec<f64> = lines
        .iter()
        .flat_map(|line| {
            [
                line.from[0],
                line.from[1],
                line.to[0],
                line.to[1],
                line.familiarity,
            ]
        })
        .collect();
    let expected: Vec<f64> = serde_json::from_value(heat["lines"].clone()).expect("lines");
    assert_eq!(drawn, expected);
    for tile in heat["tiles"].as_array().expect("tiles") {
        let coordinate = |key: &str| tile[key].as_u64().expect("a coordinate") as u32;
        let alpha = heat_alpha(&lines, coordinate("z"), coordinate("x"), coordinate("y"));
        assert_eq!(alpha.len(), HEAT_TILE_SIZE * HEAT_TILE_SIZE);
        let pixels: Vec<(usize, u8)> = alpha
            .iter()
            .enumerate()
            .filter(|&(_, &value)| value != 0)
            .map(|(pixel, &value)| (pixel, value))
            .collect();
        let expected: Vec<(usize, u8)> =
            serde_json::from_value(tile["pixels"].clone()).expect("pixels");
        assert_eq!(pixels, expected, "z{}", coordinate("z"));
    }
}

#[test]
fn the_gaps_drawn_shut_are_the_webs() {
    let joins = &fixture()["joins"];
    let graph = graph(&fixture(), joins["graph"].as_str().expect("a graph"));
    let strengths =
        |value: &Value| -> Vec<u8> { serde_json::from_value(value.clone()).expect("strengths") };
    for case in joins["cases"].as_array().expect("cases") {
        assert_eq!(
            join_walks(&graph, &strengths(&case["walked"])),
            strengths(&case["drawn"]),
            "{}",
            case["name"]
        );
    }
}
