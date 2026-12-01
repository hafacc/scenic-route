//! The rest of the worker's answers, from shared/fixtures/routes/<city>.plans.json: sun and shade
//! searches, walk familiarity, full plans with their cards and Google pins, the pollen wind lean,
//! the route cache and the drag solver.
//!
//! Plans, wind plans and the route cache may differ from the TS within a tolerance: a route passes
//! if it matches exactly, or if its travel time is within `ROUTE_TOLERANCE` of the recorded one,
//! and then counts as differing; a card's score, color and pins must match only where its route
//! does. Like the golden routes, a city whose local files
//! are missing or changed since the fixtures were written is skipped.
//!
//! Run in release: `cargo test --release -p scenic-core --test golden_plans -- --nocapture`.

mod common;

use std::collections::HashMap;
use std::fs;

use common::{
    CITIES, Tally, city_config, close, departure_clock, feeds, load_graph, number, public,
    read_json, repo, result_mismatch, search_mismatch, snap_trips, stale_input, step_codes,
};
use scenic_core::{
    DecodeError, DragEnd, Factor, FamiliarField, LocalClock, MAX_WAYPOINTS, PlanReply, Router,
    Snap, SnapIndex, WalkRecord, WaypointPlan, Weights, Wind, WindRequest,
};
use serde_json::Value;

// Relative; how far a planned route's travel time may stray from the TS's and still pass.
const ROUTE_TOLERANCE: f64 = 1e-3;

/// A z14 pollen-field tile layer's RGBA, decoded by libwebp; None where the tile does not exist.
fn load_tile(layer: usize, tile_x: i64, tile_y: i64) -> Result<Option<Vec<u8>>, DecodeError> {
    let path = public(&format!(
        "tiles/pollen-field/{layer}/14/{tile_x}/{tile_y}.webp"
    ));
    let Ok(bytes) = fs::read(&path) else {
        return Ok(None);
    };
    let image = webp::Decoder::new(&bytes)
        .decode()
        .ok_or_else(|| DecodeError::Invalid(format!("{} does not decode", path.display())))?;
    if image.is_alpha() {
        Ok(Some(image.to_vec()))
    } else {
        Ok(Some(
            image
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
                .collect(),
        ))
    }
}

fn factor_key(factor: Option<Factor>) -> Value {
    factor.map_or(Value::Null, |factor| Value::from(factor.key()))
}

/// Why a plan's pins differ from a `planWaypoints` record, or None when they match.
fn waypoints_mismatch(plan: &WaypointPlan, golden: &Value) -> Option<String> {
    let pins = golden["waypoints"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let same = golden["candidateCount"].as_u64() == Some(plan.candidate_count as u64)
        && golden["rides"].as_bool() == Some(plan.rides)
        && close(plan.lost_seconds, number(&golden["lostSeconds"]))
        && pins.len() == plan.waypoints.len()
        && pins.iter().zip(&plan.waypoints).all(|(pin, waypoint)| {
            close(waypoint.lat, number(&pin["lat"])) && close(waypoint.lng, number(&pin["lng"]))
        });
    (!same).then(|| format!("{plan:?} vs {golden}"))
}

/// Compares a plan's answer with a `planRecord` of golden-plans.ts, tallying each part.
fn check_plan(
    router: &Router,
    tally: &mut Tally,
    section: &str,
    context: &str,
    reply: &PlanReply,
    weights: &Weights,
    golden: &Value,
) {
    let recorded = golden["routes"].as_array().expect("routes");
    let routes = &reply.plan.routes;
    let mut all_same = routes.len() == recorded.len();
    let route_label = format!("{section} route");
    if routes.len() != recorded.len() {
        tally.check(
            &format!("{section} cards"),
            || context.to_owned(),
            Some(format!("{} cards vs {}", routes.len(), recorded.len())),
        );
    }
    for (index, (route, expected)) in routes.iter().zip(recorded).enumerate() {
        let Some(reason) = result_mismatch(&route.result, &expected["result"]) else {
            tally.check(&route_label, String::new, None);
            tally.check(
                &format!("{section} scenicScore"),
                || format!("{context} card {index}"),
                (!close(route.scenic_score, number(&expected["scenicScore"])))
                    .then(|| format!("{} vs {}", route.scenic_score, expected["scenicScore"])),
            );
            tally.check(
                &format!("{section} colorFactor"),
                || format!("{context} card {index}"),
                (factor_key(route.color_factor) != expected["colorFactor"])
                    .then(|| format!("{:?} vs {}", route.color_factor, expected["colorFactor"])),
            );
            let pins = router.waypoints(&route.result.steps, weights, MAX_WAYPOINTS);
            tally.check(
                &format!("{section} waypoints"),
                || format!("{context} card {index}"),
                waypoints_mismatch(&pins, &expected["waypoints"]),
            );
            continue;
        };
        all_same = false;
        let travel = route.result.travel_seconds;
        let expected_travel = number(&expected["result"]["travelSeconds"]);
        if (travel - expected_travel).abs() <= ROUTE_TOLERANCE * expected_travel.abs() {
            tally.differs(&route_label);
        } else {
            tally.check(
                &route_label,
                || format!("{context} card {index}"),
                Some(reason),
            );
        }
        for part in ["scenicScore", "colorFactor", "waypoints"] {
            tally.differs(&format!("{section} {part}"));
        }
    }
    let best_by_factor: serde_json::Map<String, Value> = reply
        .plan
        .best_by_factor
        .iter()
        .map(|(factor, index)| (factor.key().to_owned(), Value::from(*index)))
        .collect();
    let wind = reply.wind.map_or(
        Value::Null,
        |stats| serde_json::json!({ "nearEdges": stats.near_edges, "plans": stats.plans }),
    );
    let details = [
        ("bestByFactor", Value::Object(best_by_factor)),
        ("searches", Value::from(reply.plan.searches)),
        ("wind", wind),
    ];
    for (name, value) in details {
        let label = format!("{section} {name}");
        if value == golden[name] {
            tally.check(&label, String::new, None);
        } else if !all_same {
            tally.differs(&label);
        } else {
            tally.check(
                &label,
                || context.to_owned(),
                Some(format!("{value} vs {}", golden[name])),
            );
        }
    }
}

/// A city loaded for the plan checks.
struct City {
    golden: Value,
    plans: Value,
    router: Router,
    snaps: Vec<(Snap, Snap)>,
    // Per trip, its departure's index.
    departure_of: Vec<usize>,
    clocks: Vec<LocalClock>,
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
        let clocks = departures
            .iter()
            .map(|departure| departure_clock(&golden, departure))
            .collect();
        let departure_of = golden["trips"]
            .as_array()
            .expect("trips")
            .iter()
            .map(|trip| {
                departures
                    .iter()
                    .position(|departure| departure["local"] == trip["departure"])
                    .expect("a departure")
            })
            .collect();
        let (config, has_pollen) = city_config(city);
        let router = Router::new(graph, config, feeds(city, has_pollen));
        Some(Self {
            golden,
            plans,
            router,
            snaps,
            departure_of,
            clocks,
        })
    }

    fn weights(&self, variant: &str) -> Option<Weights> {
        let weights = self.plans["variants"].get(variant)?;
        Some(serde_json::from_value(weights.clone()).expect("weights"))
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

    /// As golden-plans.ts's `searched`: per departure and variant, a prepare and the picked trips.
    fn check_searches(
        &mut self,
        tally: &mut Tally,
        section: &str,
        variants: &[&str],
        every: usize,
    ) {
        let recorded = self.plans[section].clone();
        for (slot, clock) in self.clocks.clone().iter().enumerate() {
            for variant in variants {
                let Some(weights) = self.weights(variant) else {
                    continue;
                };
                let report = self.router.prepare(clock, &weights);
                assert!(report.shade.is_none(), "{variant}: {report:?}");
                for (index, (start, dest)) in self.snaps.clone().iter().enumerate() {
                    if self.departure_of[index] != slot || index % 3 != every {
                        continue;
                    }
                    let route = self.router.search(start, dest, &weights);
                    let golden = &recorded[index.to_string()][*variant];
                    tally.check(
                        &format!("{section} {variant}"),
                        || format!("trip {index}"),
                        search_mismatch(route.as_ref(), golden),
                    );
                }
            }
        }
    }

    /// As golden-plans.ts's `plans`: each picked trip planned for its variant, familiar set to match.
    fn check_plans(&mut self, tally: &mut Tally, field: &FamiliarField) {
        for plan in self.plans["plans"].as_array().expect("plans").clone() {
            let index = plan["trip"].as_u64().expect("trip") as usize;
            let variant = plan["variant"].as_str().expect("variant");
            let weights = self.weights(variant).expect("weights");
            self.router
                .set_familiar((weights.familiar != 0.0).then(|| field.clone()));
            let clock = self.clocks[self.departure_of[index]];
            let (start, dest) = self.snaps[index];
            let reply = self.router.plan(&start, &dest, &clock, &weights, None);
            let context = format!("trip {index} {variant}");
            check_plan(
                &self.router,
                tally,
                "plans",
                &context,
                &reply,
                &weights,
                &plan,
            );
        }
        self.router.set_familiar(None);
    }

    /// As golden-plans.ts's `windPlans`: the pollen lens leaned by the fixed winds.
    fn check_wind_plans(&mut self, tally: &mut Tally) {
        let Some(weights) = self.weights("pollen") else {
            return;
        };
        let winds: Vec<Option<Wind>> = self.plans["winds"]
            .as_array()
            .expect("winds")
            .iter()
            .map(|wind| {
                (!wind.is_null()).then(|| Wind {
                    from_deg: number(&wind["fromDeg"]),
                    speed: number(&wind["speed"]),
                })
            })
            .collect();
        for plan in self.plans["windPlans"]
            .as_array()
            .expect("windPlans")
            .clone()
        {
            let index = plan["trip"].as_u64().expect("trip") as usize;
            let repeat = plan["repeat"].as_u64().expect("repeat");
            let mut clock = self.clocks[self.departure_of[index]];
            if repeat == 1 {
                clock.seconds_of_day += 60;
                clock.epoch_ms += 60_000;
            }
            assert_eq!(clock.epoch_ms as f64, number(&plan["dateMs"]));
            let (start, dest) = self.snaps[index];
            let mut load = load_tile;
            let request = WindRequest {
                winds: &winds,
                load: &mut load,
            };
            let reply = self
                .router
                .plan(&start, &dest, &clock, &weights, Some(request));
            let context = format!("trip {index} repeat {repeat}");
            check_plan(
                &self.router,
                tally,
                "windPlans",
                &context,
                &reply,
                &weights,
                &plan,
            );
        }
        self.router.clear_wind();
    }

    /// As golden-plans.ts's route cache sequences: one slider at a time, then a gate and a reset.
    fn check_route_cache(&mut self, tally: &mut Tally) {
        let natural = self.weights("naturalist").expect("naturalist weights");
        for sequence in self.plans["routeCache"]
            .as_array()
            .expect("routeCache")
            .clone()
        {
            let index = sequence["trip"].as_u64().expect("trip") as usize;
            let clock = self.clocks[self.departure_of[index]];
            let (start, dest) = self.snaps[index];
            let mut frames: Vec<(Weights, bool)> = [1.0, 0.5, 0.25, 0.5, 0.75, 0.375, 1.0]
                .into_iter()
                .map(|scale| {
                    let weights = Weights {
                        tree: natural.tree * scale,
                        ..natural
                    };
                    (weights, false)
                })
                .collect();
            let gated = Weights {
                allow_ferries: false,
                ..natural
            };
            frames.push((gated, false));
            frames.push((
                Weights {
                    highway: 0.0,
                    ..gated
                },
                false,
            ));
            frames.push((
                Weights {
                    highway: 0.0,
                    ..gated
                },
                true,
            ));
            frames.push((
                Weights {
                    tree: 0.3,
                    highway: 1.0,
                    ..natural
                },
                false,
            ));
            self.router.reset_cache();
            let recorded = sequence["frames"].as_array().expect("frames");
            assert_eq!(recorded.len(), frames.len());
            for (frame, ((weights, reset), expected)) in
                frames.into_iter().zip(recorded).enumerate()
            {
                assert_eq!(expected["reset"].as_bool(), Some(reset));
                if reset {
                    self.router.reset_cache();
                }
                self.router.prepare(&clock, &weights);
                let answer = self.router.route(&start, &dest, &weights);
                let steps = answer.result.as_ref().map(step_codes);
                let expected_steps: Option<Vec<i64>> = expected["steps"]
                    .as_array()
                    .map(|steps| steps.iter().filter_map(Value::as_i64).collect());
                let context = || format!("trip {index} frame {frame}");
                if steps == expected_steps {
                    tally.check("routeCache steps", context, None);
                    tally.check(
                        "routeCache changed",
                        context,
                        (expected["changed"].as_bool() != Some(answer.changed))
                            .then(|| format!("{} vs {}", answer.changed, expected["changed"])),
                    );
                } else {
                    tally.check(
                        "routeCache steps",
                        context,
                        Some(format!("{steps:?} vs {expected_steps:?}")),
                    );
                    tally.differs("routeCache changed");
                }
            }
        }
    }

    fn check_drags(&mut self, tally: &mut Tally) {
        let trip_count = self.snaps.len();
        for drag in self.plans["drags"].as_array().expect("drags").clone() {
            let index = drag["trip"].as_u64().expect("trip") as usize;
            let clock = self.clocks[self.departure_of[index]];
            let weights = self
                .weights(drag["variant"].as_str().expect("variant"))
                .expect("weights");
            let which = if drag["which"] == "dest" {
                DragEnd::Dest
            } else {
                DragEnd::Start
            };
            let (start, dest) = self.snaps[index];
            self.router.prepare(&clock, &weights);
            let drawn = self.router.search(&start, &dest, &weights);
            let anchor = if which == DragEnd::Dest { start } else { dest };
            let anchor_seconds = if which == DragEnd::Dest {
                0.0
            } else {
                drawn.map_or(0.0, |route| route.travel_seconds)
            };
            tally.check(
                "drag anchorSeconds",
                || format!("trip {index}"),
                common::close(anchor_seconds, number(&drag["anchorSeconds"]))
                    .then_some(())
                    .map_or_else(
                        || Some(format!("{anchor_seconds} vs {}", drag["anchorSeconds"])),
                        |()| None,
                    ),
            );
            self.router.drag_start(which);
            let frames = drag["frames"].as_array().expect("frames");
            for (frame, offset) in frames.iter().zip([1, 2, 0]) {
                let (other_start, other_dest) = self.snaps[(index + offset) % trip_count];
                let moving = if which == DragEnd::Dest {
                    other_dest
                } else {
                    other_start
                };
                assert_eq!(moving.edge as f64, number(&frame["moving"]["edge"]));
                self.router.prepare(&clock, &weights);
                self.router.wind_for(clock.epoch_ms as f64, &[anchor.edge]);
                let result = self
                    .router
                    .drag_move(&anchor, &moving, &weights, anchor_seconds);
                let outcome = match (&result, frame["result"].is_null()) {
                    (None, true) => None,
                    (None, false) => Some("no route, the TS found one".to_owned()),
                    (Some(_), true) => Some("a route, the TS found none".to_owned()),
                    (Some(route), false) => result_mismatch(route, &frame["result"]),
                };
                tally.check(
                    &format!("drag {}", drag["which"].as_str().unwrap_or_default()),
                    || format!("trip {index} offset {offset}"),
                    outcome,
                );
            }
            self.router.drag_end();
        }
    }
}

#[test]
fn reproduces_the_golden_plans() {
    let mut failed = Vec::new();
    for city in CITIES {
        let Some(mut loaded) = City::load(city) else {
            continue;
        };
        let _ = &loaded.golden;
        let mut tally = Tally::default();
        loaded.check_searches(
            &mut tally,
            "shade",
            &["naturalist:sun", "naturalist:shade", "rain:shade"],
            0,
        );
        let field = loaded.familiar_field().expect("a familiar field");
        loaded.router.set_familiar(Some(field.clone()));
        loaded.check_searches(
            &mut tally,
            "familiarRoutes",
            &["naturalist:familiar", "naturalist:new"],
            1,
        );
        loaded.router.set_familiar(None);
        loaded.check_plans(&mut tally, &field);
        loaded.check_wind_plans(&mut tally);
        loaded.check_route_cache(&mut tally);
        loaded.check_drags(&mut tally);
        failed.extend(tally.report(city));
    }
    assert!(
        failed.is_empty(),
        "golden plans differ: {}",
        failed.join(", ")
    );
}
