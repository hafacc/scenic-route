//! Where a walker is along a chosen route: the web's `src/routing/nav-progress.ts`.

use crate::directions::{Maneuver, ManeuverKind};
use crate::js::{js_cos, js_hypot};
use crate::search::RouteResult;
use crate::snap::LatLng;

/// Beyond this the walker isn't following the route, so there is no progress.
pub const OFF_ROUTE_METERS: f64 = 60.0;

const METERS_PER_DEGREE_LAT: f64 = 111_320.0;

/// A walker's place along a route and its directions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavProgress {
    /// How far along the route the walker is.
    pub along_meters: f64,
    /// What is left to the destination along the route.
    pub remaining_meters: f64,
    /// How far off the route's line the walker stands.
    pub off_route_meters: f64,
    /// The maneuver whose span the walker is within.
    pub current_maneuver: usize,
    /// The next maneuver to act on, past any wait row.
    pub next_maneuver: usize,
    /// Along the route from the walker to the next maneuver's start.
    pub distance_to_next_meters: f64,
}

fn project_to_segment(start: (f64, f64), end: (f64, f64)) -> (f64, f64) {
    let (start_x, start_y) = start;
    let delta_x = end.0 - start_x;
    let delta_y = end.1 - start_y;
    let length_sq = delta_x * delta_x + delta_y * delta_y;
    let param = if length_sq > 0.0 {
        ((-start_x * delta_x - start_y * delta_y) / length_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let closest_x = start_x + param * delta_x;
    let closest_y = start_y + param * delta_y;
    (param, js_hypot(-closest_x, -closest_y))
}

/// The walker's progress along `result` with its `maneuvers`; None farther than
/// [`OFF_ROUTE_METERS`] from it.
pub fn nav_progress(
    result: &RouteResult,
    maneuvers: &[Maneuver],
    user: LatLng,
) -> Option<NavProgress> {
    let (lats, lngs) = (&result.lats, &result.lngs);
    if lats.len() < 2 || maneuvers.is_empty() {
        return None;
    }
    // Accurate to well under a meter across a city-scale route.
    let meters_per_degree_lng =
        METERS_PER_DEGREE_LAT * js_cos(user.lat * std::f64::consts::PI / 180.0);
    let to_frame = |lat: f64, lng: f64| {
        (
            (lng - user.lng) * meters_per_degree_lng,
            (lat - user.lat) * METERS_PER_DEGREE_LAT,
        )
    };
    let mut best_distance = f64::INFINITY;
    let mut best_along = 0.0;
    let mut cumulative = 0.0;
    let mut previous = to_frame(lats[0], lngs[0]);
    for vertex in 1..lats.len() {
        let current = to_frame(lats[vertex], lngs[vertex]);
        let segment_length = js_hypot(current.0 - previous.0, current.1 - previous.1);
        let (param, distance) = project_to_segment(previous, current);
        if distance < best_distance {
            best_distance = distance;
            best_along = cumulative + param * segment_length;
        }
        cumulative += segment_length;
        previous = current;
    }
    if best_distance > OFF_ROUTE_METERS {
        return None;
    }
    let last_index = maneuvers.len() - 1;
    // Starts are non-decreasing, so the scan stops at the first past the walker.
    let current_maneuver = maneuvers
        .iter()
        .take_while(|maneuver| maneuver.start_meters <= best_along)
        .count()
        .saturating_sub(1);
    let following = (current_maneuver + 1).min(last_index);
    // A wait is nothing to act on: the ride it stands before is what comes next.
    let next_maneuver = if maneuvers[following].kind == ManeuverKind::Wait && following < last_index
    {
        following + 1
    } else {
        following
    };
    Some(NavProgress {
        along_meters: best_along,
        remaining_meters: (cumulative - best_along).max(0.0),
        off_route_meters: best_distance,
        current_maneuver,
        next_maneuver,
        distance_to_next_meters: (maneuvers[next_maneuver].start_meters - best_along).max(0.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::EdgeKind;
    use crate::search::{PricedSeconds, RouteFactors, RouteStep};
    use crate::snap::Snap;

    // The cases of web/src/routing/nav-progress.test.ts: an L north from A to B, then east to C.
    const START_LAT: f64 = 40.74;
    const START_LNG: f64 = -73.99;
    const CORNER_LAT: f64 = 40.741;
    const EAST_LNG: f64 = -73.988;

    fn meters_per_degree_lng() -> f64 {
        METERS_PER_DEGREE_LAT * (CORNER_LAT * std::f64::consts::PI / 180.0).cos()
    }

    fn north_leg() -> f64 {
        (CORNER_LAT - START_LAT) * METERS_PER_DEGREE_LAT
    }

    fn east_leg() -> f64 {
        (EAST_LNG - START_LNG) * meters_per_degree_lng()
    }

    fn maneuver(kind: ManeuverKind, start_meters: f64, at: LatLng) -> Maneuver {
        Maneuver {
            kind,
            text: String::new(),
            name: None,
            side: None,
            turn: None,
            length_meters: 0.0,
            start_meters,
            duration_seconds: None,
            stops: None,
            ride: None,
            station: None,
            door: None,
            departure_seconds: None,
            step_range: (0, 0),
            at,
        }
    }

    fn user_at(along: f64) -> LatLng {
        if along <= north_leg() {
            LatLng {
                lat: START_LAT + along / METERS_PER_DEGREE_LAT,
                lng: START_LNG,
            }
        } else {
            LatLng {
                lat: CORNER_LAT,
                lng: START_LNG + (along - north_leg()) / meters_per_degree_lng(),
            }
        }
    }

    fn route() -> RouteResult {
        let end = Snap {
            edge: 0,
            meters_from_a: 0.0,
            point: LatLng { lat: 0.0, lng: 0.0 },
            distance_meters: 0.0,
            component: 0,
        };
        RouteResult {
            lats: vec![START_LAT, CORNER_LAT, CORNER_LAT],
            lngs: vec![START_LNG, START_LNG, EAST_LNG],
            steps: vec![RouteStep {
                edge: 0,
                forward: true,
                kind: EdgeKind::Sidewalk,
                side: None,
                name: None,
                cover: 0.0,
                length_meters: 0.0,
            }],
            cost: 0.0,
            length_meters: 0.0,
            walk_meters: 0.0,
            travel_seconds: 0.0,
            transit_seconds: 0.0,
            rides: Vec::new(),
            ferries: Vec::new(),
            factors: RouteFactors::default(),
            familiar: 0.0,
            sheds: 0.0,
            factor_seconds: RouteFactors::default(),
            priced_seconds: PricedSeconds::default(),
            start: end,
            dest: end,
        }
    }

    fn maneuvers() -> Vec<Maneuver> {
        vec![
            maneuver(ManeuverKind::Start, 0.0, user_at(0.0)),
            maneuver(ManeuverKind::Turn, north_leg(), user_at(north_leg())),
            maneuver(
                ManeuverKind::Arrive,
                north_leg() + east_leg(),
                user_at(north_leg() + east_leg()),
            ),
        ]
    }

    #[test]
    fn a_point_near_the_start_points_at_the_first_action() {
        let along = north_leg() / 5.0;
        let progress = nav_progress(&route(), &maneuvers(), user_at(along)).expect("on the route");
        assert_eq!((progress.current_maneuver, progress.next_maneuver), (0, 1));
        assert!(progress.off_route_meters < 1.0);
        assert!((progress.along_meters - along).abs() < 0.05);
        assert!((progress.distance_to_next_meters - (north_leg() - along)).abs() < 0.05);
    }

    #[test]
    fn a_mid_route_point_sits_in_the_second_maneuver() {
        let progress = nav_progress(
            &route(),
            &maneuvers(),
            LatLng {
                lat: CORNER_LAT,
                lng: (START_LNG + EAST_LNG) / 2.0,
            },
        )
        .expect("on the route");
        assert_eq!((progress.current_maneuver, progress.next_maneuver), (1, 2));
        assert!((progress.remaining_meters - east_leg() / 2.0).abs() < 0.05);
    }

    #[test]
    fn a_point_far_off_the_route_has_no_progress() {
        let far = LatLng {
            lat: CORNER_LAT + 0.01,
            lng: EAST_LNG,
        };
        assert_eq!(nav_progress(&route(), &maneuvers(), far), None);
    }

    #[test]
    fn a_wait_is_skipped_for_the_ride_after_it() {
        let mut rows = maneuvers();
        rows.insert(
            1,
            maneuver(ManeuverKind::Wait, north_leg(), user_at(north_leg())),
        );
        let progress =
            nav_progress(&route(), &rows, user_at(north_leg() / 2.0)).expect("on the route");
        assert_eq!((progress.current_maneuver, progress.next_maneuver), (0, 2));
    }
}
