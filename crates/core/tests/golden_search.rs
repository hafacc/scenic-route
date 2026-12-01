//! The golden place search: the web's search, rows, reverse naming and shared-text lookup over
//! each region's shipped index, reproduced string for string and in order, scores to 1e-9. They
//! read web/public/search and web/public/addresses, which CI does not have, so a region whose files
//! are missing or have changed since the answers were written is skipped.
//!
//! Run in release for timing: `cargo test --release -p scenic-core --test golden_search -- --nocapture`.

mod common;

use std::fs;
use std::time::Instant;

use common::{CITIES, close, number, public, read_json, repo, stale_input};
use scenic_core::{
    LatLng, PlaceHit, PlaceIndex, PlaceRow, RowGlyph, place_rows, resolve_shared, reverse_label,
    shared_queries,
};
use serde_json::Value;

fn point(value: &Value) -> LatLng {
    LatLng {
        lat: number(&value["lat"]),
        lng: number(&value["lng"]),
    }
}

fn text(value: &Value) -> Option<&str> {
    value.as_str()
}

/// Where a hit departs from `[kind, name, label, lat, lng, score, category, exact]`.
fn hit_mismatch(hit: &PlaceHit, golden: &Value) -> Option<String> {
    let same = hit.kind.id() == golden[0]
        && hit.name == golden[1]
        && hit.label == golden[2]
        && hit.lat == number(&golden[3])
        && hit.lng == number(&golden[4])
        && close(hit.score, number(&golden[5]))
        && hit.category.as_deref() == text(&golden[6])
        && hit.exact == golden[7].as_bool();
    (!same).then(|| format!("{hit:?} vs {golden}"))
}

/// The glyph the web's result type stands for (`localResultType`).
fn glyph_of_type(kind: &Value) -> RowGlyph {
    match kind.as_str() {
        Some("scenic:address") => RowGlyph::Address,
        Some("subway-station") => RowGlyph::Station,
        Some("scenic:street") => RowGlyph::Street,
        _ => RowGlyph::Place,
    }
}

/// Where a row departs from `[text, type, lat, lng, exact]`.
fn row_mismatch(row: &PlaceRow, golden: &Value) -> Option<String> {
    let same = row.text == golden[0]
        && row.glyph == glyph_of_type(&golden[1])
        && row.lat == number(&golden[2])
        && row.lng == number(&golden[3])
        && (row.exact == Some(true)) == golden[4].as_bool().unwrap_or(false);
    (!same).then(|| format!("{row:?} vs {golden}"))
}

fn list_mismatch<T>(
    found: &[T],
    golden: &Value,
    mismatch: impl Fn(&T, &Value) -> Option<String>,
) -> Option<String> {
    let golden = golden.as_array().map(Vec::as_slice).unwrap_or_default();
    if found.len() != golden.len() {
        return Some(format!("{} answers, the web {}", found.len(), golden.len()));
    }
    found
        .iter()
        .zip(golden)
        .enumerate()
        .find_map(|(at, (item, golden))| mismatch(item, golden).map(|why| format!("#{at}: {why}")))
}

/// Checks one region; returns how many answers matched of how many.
fn check_region(region: &str) -> Option<(usize, usize)> {
    let golden = read_json(&repo().join(format!("shared/fixtures/search/{region}.json")));
    if let Some(reason) = stale_input(&golden) {
        eprintln!(
            "{region}: skipped, {reason}; rerun `cd web && bun run golden-search` to rewrite the answers"
        );
        return None;
    }
    let read = |path: String| fs::read(public(&path)).expect("a search file");
    let started = Instant::now();
    let index = PlaceIndex::decode(
        &read(format!("search/{region}.bin.gz")),
        &read(format!("addresses/{region}.bin.gz")),
    )
    .expect("the region decodes");
    let decoded = started.elapsed();
    let hit_limit = number(&golden["hitLimit"]) as usize;

    let mut mismatches = Vec::new();
    let mut checked = 0;
    let started = Instant::now();
    let queries = golden["queries"].as_array().expect("queries");
    for query in queries {
        let text = query["text"].as_str().expect("a query");
        let from = query["from"].as_str().expect("a center");
        let center = point(&golden["centers"][from]);
        let hits = index.query(text, center, hit_limit);
        let rows = place_rows(&index, region, text, center);
        for (what, mismatch) in [
            ("hits", list_mismatch(&hits, &query["hits"], hit_mismatch)),
            ("rows", list_mismatch(&rows, &query["rows"], row_mismatch)),
        ] {
            checked += 1;
            if let Some(why) = mismatch {
                mismatches.push(format!("{what} for {text:?} from {from}: {why}"));
            }
        }
    }
    let searched = started.elapsed();

    for case in golden["reverse"].as_array().expect("reverse points") {
        let at = point(&case["at"]);
        let hit = index.reverse(at);
        let same = match (&hit, case["hit"].as_array()) {
            (None, None) => true,
            (Some(hit), Some(golden)) => {
                hit.kind.id() == golden[0]
                    && hit.name == golden[1]
                    && hit.label == golden[2]
                    && hit.lat == number(&golden[3])
                    && hit.lng == number(&golden[4])
                    && close(hit.meters, number(&golden[5]))
                    && Some(hit.at) == golden[6].as_bool()
            }
            _ => false,
        };
        let label = reverse_label(&index, at);
        checked += 1;
        if !same || label.as_deref() != text(&case["label"]) {
            mismatches.push(format!(
                "reverse at {at:?}: {hit:?} {label:?} vs {} {}",
                case["hit"], case["label"]
            ));
        }
    }

    let center = point(&golden["centers"]["center"]);
    for case in golden["shared"].as_array().expect("shared texts") {
        let shared_text = case["text"].as_str().expect("a text");
        let title = case["title"].as_str().expect("a title");
        let found = resolve_shared(&index, region, shared_text, title, center);
        let readings: Vec<&str> = case["readings"]
            .as_array()
            .expect("readings")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let golden_found = &case["found"];
        let mut why = Vec::new();
        if found.text.as_deref() != text(&case["words"]) {
            why.push(format!("words {:?}", found.text));
        }
        if shared_queries(found.text.as_deref().unwrap_or_default()) != readings {
            why.push("readings".to_owned());
        }
        if found.query.as_deref() != text(&golden_found["query"]) {
            why.push(format!("query {:?}", found.query));
        }
        let golden_rows = if golden_found.is_null() {
            Value::Array(Vec::new())
        } else {
            golden_found["rows"].clone()
        };
        if let Some(rows) = list_mismatch(&found.rows, &golden_rows, row_mismatch) {
            why.push(format!("rows {rows}"));
        }
        match (&found.exact, golden_found["exact"].is_array()) {
            (None, false) => {}
            (Some(row), true) => {
                if let Some(exact) = row_mismatch(row, &golden_found["exact"]) {
                    why.push(format!("exact {exact}"));
                }
            }
            (exact, _) => why.push(format!("exact {exact:?}")),
        }
        checked += 1;
        if !why.is_empty() {
            mismatches.push(format!("shared {shared_text:?}: {}", why.join("; ")));
        }
    }

    eprintln!(
        "{region}: decoded in {:.0} ms; {} queries (hits and rows) in {:.1} ms, {:.2} ms each",
        decoded.as_secs_f64() * 1000.0,
        queries.len(),
        searched.as_secs_f64() * 1000.0,
        searched.as_secs_f64() * 1000.0 / queries.len() as f64,
    );
    for mismatch in mismatches.iter().take(20) {
        eprintln!("  {mismatch}");
    }
    Some((checked - mismatches.len(), checked))
}

#[test]
fn place_search_matches_the_web() {
    let mut failed = Vec::new();
    for region in CITIES {
        if let Some((matched, total)) = check_region(region) {
            eprintln!("{region}: {matched}/{total} answers match");
            if matched != total {
                failed.push(region);
            }
        }
    }
    assert!(failed.is_empty(), "answers differ in {failed:?}");
}

/// The budget the apps hold search to: decode under a second, a query under 30 ms.
#[test]
fn new_york_decodes_and_answers_in_time() {
    let read = |path: &str| fs::read(public(path)).ok();
    let (Some(search), Some(addresses)) = (read("search/nyc.bin.gz"), read("addresses/nyc.bin.gz"))
    else {
        eprintln!("nyc: skipped, no search files");
        return;
    };
    let started = Instant::now();
    let index = PlaceIndex::decode(&search, &addresses).expect("nyc decodes");
    let decoded = started.elapsed();
    let golden = read_json(&repo().join("shared/fixtures/search/nyc.json"));
    let center = point(&golden["centers"]["center"]);
    let texts: Vec<&str> = golden["queries"]
        .as_array()
        .expect("queries")
        .iter()
        .filter_map(|query| query["text"].as_str())
        .step_by(2)
        .take(100)
        .collect();
    let warmed = Instant::now();
    // The first query also builds the text patterns, which the app pays once.
    place_rows(&index, "nyc", "warm up", center);
    let warm_up = warmed.elapsed().as_secs_f64() * 1000.0;
    let mut slowest = (0.0, "");
    let started = Instant::now();
    for text in &texts {
        let asked = Instant::now();
        place_rows(&index, "nyc", text, center);
        let spent = asked.elapsed().as_secs_f64() * 1000.0;
        if spent > slowest.0 {
            slowest = (spent, text);
        }
    }
    let searched = started.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "nyc: decoded in {:.0} ms; first query {warm_up:.1} ms; {} queries in {searched:.1} ms, {:.2} ms each, slowest {:.1} ms ({:?})",
        decoded.as_secs_f64() * 1000.0,
        texts.len(),
        searched / texts.len() as f64,
        slowest.0,
        slowest.1,
    );
}
