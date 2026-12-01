//! Every GeoJSON overlay in every region against the web's own features.
//!
//! `bun run scripts/overlay-features.ts <dir>` in web/ writes the web's FeatureCollections; point
//! SCENIC_WEB_FEATURES at that directory (and SCENIC_PUBLIC_DIR at the data the script read) and
//! run `cargo test --release -p scenic-core --test overlay_features -- --nocapture` for the
//! per-source report and timings. Skips where either is missing, as CI has neither.

mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::single::SingleFloatOverlay;
use scenic_core::{
    PointOverlay, Subway, Theme, area_features, ferry_features, point_features, station_bullets,
    station_features, subway_line_features,
};
use serde_json::Value;

use common::{CITIES, public};

// Relative, as the golden routes; the lanes' vertices are sums of a few thousand terms.
const TOLERANCE: f64 = 1e-9;
// The even-odd split is i_overlay's rather than polygon-clipping's, compared by the pieces of area
// the two don't share: they start, order and split rings differently, and polygon-clipping's
// tolerances add a few slivers along self-crossing rings, the widest 5 cm across on average.
const SLIVER_TOLERANCE_M: f64 = 0.1;

type Build = fn(&[u8], &str) -> Vec<u8>;

const SOURCES: [(&str, &str, Build); 7] = [
    ("landmarks", "landmarks", |bytes, _| {
        point_features(bytes, PointOverlay::Landmarks).expect("landmarks")
    }),
    ("art", "art", |bytes, _| {
        point_features(bytes, PointOverlay::Art).expect("art")
    }),
    ("legacy", "legacy", |bytes, _| {
        point_features(bytes, PointOverlay::Legacy).expect("legacy")
    }),
    ("historic", "historic", |bytes, _| {
        area_features(bytes).expect("historic")
    }),
    ("ferries", "ferries", |bytes, _| {
        ferry_features(bytes).expect("ferries")
    }),
    ("subway", "subway", |bytes, _| {
        subway_line_features(&Subway::decode(bytes).expect("subway"))
    }),
    ("subway-stations", "subway", |bytes, region| {
        station_features(region, &Subway::decode(bytes).expect("subway"))
    }),
];

fn close(left: f64, right: f64) -> bool {
    (left - right).abs() <= TOLERANCE * left.abs().max(right.abs()).max(1.0)
}

// The largest relative difference between two JSON values of the same shape, or None where the
// shapes, strings or types differ.
fn deviation(left: &Value, right: &Value) -> Option<f64> {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => {
            let (left, right) = (left.as_f64()?, right.as_f64()?);
            Some((left - right).abs() / left.abs().max(right.abs()).max(1.0))
        }
        (Value::Array(left), Value::Array(right)) if left.len() == right.len() => left
            .iter()
            .zip(right)
            .try_fold(0.0_f64, |worst, (left, right)| {
                Some(worst.max(deviation(left, right)?))
            }),
        (Value::Object(left), Value::Object(right)) if left.len() == right.len() => {
            left.iter().try_fold(0.0_f64, |worst, (key, value)| {
                Some(worst.max(deviation(value, right.get(key)?)?))
            })
        }
        _ if left == right => Some(0.0),
        _ => None,
    }
}

fn rings_of(geometry: &Value) -> Vec<Vec<[f64; 2]>> {
    let polygons: Vec<Vec<Vec<[f64; 2]>>> =
        serde_json::from_value(geometry["coordinates"].clone()).expect("a MultiPolygon");
    polygons
        .into_iter()
        .flatten()
        .map(|mut ring| {
            ring.pop();
            ring
        })
        .collect()
}

fn area(rings: &[Vec<[f64; 2]>]) -> f64 {
    rings
        .iter()
        .map(|ring| {
            let mut doubled = 0.0;
            for (index, [lng_a, lat_a]) in ring.iter().enumerate() {
                let [lng_b, lat_b] = ring[(index + 1) % ring.len()];
                doubled += lng_a * lat_b - lng_b * lat_a;
            }
            doubled / 2.0
        })
        .sum()
}

// The widest piece of area two even-odd fills don't share, in meters: its area over the longer
// side of its box.
fn area_mismatch(left: &Value, right: &Value) -> f64 {
    let (left, right) = (rings_of(left), rings_of(right));
    let latitude = left
        .first()
        .and_then(|ring| ring.first())
        .map_or(0.0, |point| point[1]);
    let meters_per_lng = 111_320.0 * latitude.to_radians().cos();
    left.overlay(&right, OverlayRule::Xor, FillRule::EvenOdd)
        .iter()
        .map(|shape| {
            let points = || shape.iter().flatten();
            let span = |axis: usize| {
                points().map(|point| point[axis]).fold(f64::MIN, f64::max)
                    - points().map(|point| point[axis]).fold(f64::MAX, f64::min)
            };
            let longer = (span(0) * meters_per_lng).max(span(1) * 111_320.0);
            area(shape).abs() * meters_per_lng * 111_320.0 / longer.max(f64::MIN_POSITIVE)
        })
        .fold(0.0, f64::max)
}

#[test]
fn every_overlay_matches_the_web() {
    let Some(web) = std::env::var_os("SCENIC_WEB_FEATURES").map(PathBuf::from) else {
        eprintln!("skipped: SCENIC_WEB_FEATURES names no directory of the web's features");
        return;
    };
    let mut failures = Vec::new();
    for region in CITIES {
        for (source, dir, build) in SOURCES {
            let (Ok(bytes), Ok(expected)) = (
                std::fs::read(public(&format!("{dir}/{region}.bin"))),
                std::fs::read(web.join(format!("{source}-{region}.json"))),
            ) else {
                continue;
            };
            let started = Instant::now();
            let built = build(&bytes, region);
            let cold = started.elapsed();
            let warm = (0..2)
                .map(|_| {
                    let started = Instant::now();
                    build(&bytes, region);
                    started.elapsed()
                })
                .min()
                .unwrap_or(Duration::ZERO);
            let built: Value = serde_json::from_slice(&built).expect("our JSON");
            let expected: Value = serde_json::from_slice(&expected).expect("the web's JSON");
            let ours = built["features"].as_array().expect("our features");
            let theirs = expected["features"].as_array().expect("the web's features");
            let mut worst: f64 = 0.0;
            let mut worst_area: f64 = 0.0;
            let mut differing = Vec::new();
            if ours.len() == theirs.len() {
                for (index, (ours, theirs)) in ours.iter().zip(theirs).enumerate() {
                    let split = ours["geometry"]["type"] == "MultiPolygon"
                        && theirs["geometry"]["type"] == "MultiPolygon";
                    let geometry = if split {
                        let mismatch = area_mismatch(&ours["geometry"], &theirs["geometry"]);
                        worst_area = worst_area.max(mismatch);
                        (mismatch <= SLIVER_TOLERANCE_M).then_some(0.0)
                    } else {
                        deviation(&ours["geometry"], &theirs["geometry"])
                    };
                    let properties = deviation(&ours["properties"], &theirs["properties"]);
                    match geometry.zip(properties) {
                        Some((geometry, properties)) if close(geometry.max(properties), 0.0) => {
                            worst = worst.max(geometry).max(properties);
                        }
                        _ => differing.push(index),
                    }
                }
            }
            println!(
                "{source} {region}: {} features (web {}), {} differ, worst {worst:.1e}, \
                 widest unshared sliver {worst_area:.3} m, {:.1} ms cold, {:.1} ms warm",
                ours.len(),
                theirs.len(),
                differing.len(),
                cold.as_secs_f64() * 1e3,
                warm.as_secs_f64() * 1e3,
            );
            if ours.len() != theirs.len() || !differing.is_empty() {
                if let Some(&first) = differing.first() {
                    println!("  first differing feature {first}:");
                    println!("    ours: {:.600}", ours[first].to_string());
                    println!("    web:  {:.600}", theirs[first].to_string());
                }
                failures.push(format!("{source} {region}"));
            }
        }
    }
    assert!(failures.is_empty(), "differ from the web: {failures:?}");
}

#[test]
fn every_bullet_shows_what_the_web_draws() {
    let Some(web) = std::env::var_os("SCENIC_WEB_FEATURES").map(PathBuf::from) else {
        eprintln!("skipped: SCENIC_WEB_FEATURES names no directory of the web's features");
        return;
    };
    for region in CITIES {
        let (Ok(bytes), Ok(expected)) = (
            std::fs::read(public(&format!("subway/{region}.bin"))),
            std::fs::read(web.join(format!("subway-bullets-{region}.json"))),
        ) else {
            continue;
        };
        let subway = Subway::decode(&bytes).expect("subway");
        let expected: Value = serde_json::from_slice(&expected).expect("the web's bullets");
        let expected = expected["features"].as_array().expect("images");
        for (theme, name) in [(Theme::Light, "light"), (Theme::Dark, "dark")] {
            let images = station_bullets(region, &subway, theme);
            assert_eq!(images.len(), expected.len(), "{region} {name}");
            for (image, expected) in images.iter().zip(expected) {
                assert_eq!(image.id, expected["id"], "{region} {name}");
                let routes = expected["routes"].as_array().expect("routes");
                assert_eq!(image.bullets.len(), routes.len(), "{}", image.id);
                for (bullet, route) in image.bullets.iter().zip(routes) {
                    let shown = (
                        bullet.diamond,
                        bullet.fill.as_str(),
                        bullet.label.as_ref().map(|label| label.text.as_str()),
                        bullet.label.as_ref().map(|label| label.color.as_str()),
                    );
                    let drawn = (
                        route["diamond"].as_bool().expect("diamond"),
                        route[format!("fill-{name}")].as_str().expect("fill"),
                        route["text"].as_str(),
                        route[format!("text-{name}")].as_str(),
                    );
                    assert_eq!(shown, drawn, "{} {name}", image.id);
                }
            }
            println!("bullets {region} {name}: {} images match", images.len());
        }
    }
}
