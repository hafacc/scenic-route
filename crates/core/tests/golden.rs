//! The golden routes: the web's router over 300 seeded trips per city, for every lens, reproduced
//! edge for edge. They read the local graphs and feeds under web/public/, which CI does not have, so
//! a city whose files are missing or have changed since the routes were written is skipped.
//!
//! Run in release for timing: `cargo test --release -p scenic-core --test golden -- --nocapture`.

mod common;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use common::{
    CITIES, city_config, departure_clock, feeds, load_graph, public, read_json, repo,
    search_mismatch, snap_trips, stale_input,
};
use scenic_core::{Router, SnapIndex, Weights};

/// Plans every trip of one city; returns (matched, total, time spent preparing and searching).
fn check_city(city: &str) -> Option<(usize, usize, Duration, usize)> {
    let golden_path = repo().join(format!("shared/fixtures/routes/{city}.json"));
    let golden = read_json(&golden_path);
    if let Some(reason) = stale_input(&golden) {
        eprintln!(
            "{city}: skipped, {reason}; rerun `cd web && bun run golden-routes` to rewrite the routes"
        );
        return None;
    }
    let graph = load_graph(city);
    let (config, has_pollen) = city_config(city);
    let feeds = feeds(city, has_pollen);
    let index = SnapIndex::build(&graph);

    let trips = golden["trips"].as_array().expect("trips");
    let snaps = snap_trips(city, &graph, &index, &golden);

    // In the order the web's lens bar lists them, as the golden script prepared them.
    let lens_table = read_json(&repo().join("shared/fixtures/lenses.json"));
    let lenses: Vec<(String, Weights)> = lens_table["lenses"]
        .as_array()
        .expect("lenses")
        .iter()
        .filter_map(|lens| lens["id"].as_str())
        .filter_map(|id| {
            let weights = golden["lenses"].get(id)?;
            Some((
                id.to_owned(),
                serde_json::from_value(weights.clone()).expect("weights"),
            ))
        })
        .collect();
    assert_eq!(
        lenses.len(),
        golden["lenses"]
            .as_object()
            .map_or(0, |lenses| lenses.len())
    );

    let mut router = Router::new(graph, config, feeds);
    let mut matched_by_lens: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut mismatches = Vec::new();
    let mut spent = Duration::ZERO;
    let mut searches = 0;
    for departure in golden["departures"].as_array().expect("departures") {
        let local = departure["local"].as_str().expect("local time");
        let clock = departure_clock(&golden, departure);
        for (lens, weights) in &lenses {
            let started = Instant::now();
            let report = router.prepare(&clock, weights);
            spent += started.elapsed();
            assert!(
                report.sheds.is_none() && report.pollen.is_none(),
                "{city} {lens}: {report:?}"
            );
            for (trip, (start, dest)) in trips.iter().zip(&snaps) {
                if trip["departure"].as_str() != Some(local) {
                    continue;
                }
                let started = Instant::now();
                let route = router.search(start, dest, weights);
                spent += started.elapsed();
                searches += 1;
                let entry = matched_by_lens.entry(lens.as_str()).or_default();
                entry.1 += 1;
                match search_mismatch(route.as_ref(), &trip["routes"][lens]) {
                    None => entry.0 += 1,
                    Some(reason) => mismatches.push(format!(
                        "{city} {lens} {local} {:?}: {reason}",
                        trip["from"]
                    )),
                }
            }
        }
    }
    for (lens, (matched, total)) in &matched_by_lens {
        eprintln!("{city} {lens}: {matched}/{total} match");
    }
    for line in mismatches.iter().take(20) {
        eprintln!("  {line}");
    }
    let matched = matched_by_lens.values().map(|counts| counts.0).sum();
    let total = matched_by_lens.values().map(|counts| counts.1).sum();
    Some((matched, total, spent, searches))
}

#[test]
fn reproduces_the_golden_routes() {
    let mut failed = Vec::new();
    for city in CITIES {
        if !public(&format!("routing/{city}.bin")).exists() {
            eprintln!("{city}: skipped, web/public/routing/{city}.bin is not on this machine");
            continue;
        }
        if let Some((matched, total, spent, searches)) = check_city(city) {
            eprintln!(
                "{city}: {matched}/{total} routes match; {searches} searches and their prepares took {:.1} s, {:.1} ms a search",
                spent.as_secs_f64(),
                spent.as_secs_f64() * 1000.0 / searches.max(1) as f64
            );
            if matched != total {
                failed.push(format!("{city} {matched}/{total}"));
            }
        }
    }
    assert!(
        failed.is_empty(),
        "golden routes differ: {}",
        failed.join(", ")
    );
}
