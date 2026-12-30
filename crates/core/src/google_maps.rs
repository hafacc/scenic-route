//! Google Maps links for a route: the web's `src/routing/google-maps.ts`. Google's URL scheme takes
//! no polyline, so a route reaches Google as a few waypoints.

use crate::js::to_fixed;
use crate::link::form_encode;
use crate::snap::LatLng;
use crate::waypoints::{MAX_WAYPOINTS, Waypoint};

// About 0.1 m, finer than Google's own snapping.
const COORD_DIGITS: usize = 6;

fn coordinate(lat: f64, lng: f64) -> String {
    format!(
        "{},{}",
        to_fixed(lat, COORD_DIGITS),
        to_fixed(lng, COORD_DIGITS)
    )
}

fn url(pairs: &[(&str, String)]) -> String {
    format!("https://www.google.com/maps/dir/?{}", form_encode(pairs))
}

/// The transit link: only the ends, which are the points asked for, since pins between stations
/// would be walked.
pub fn google_maps_transit_url(origin: LatLng, destination: LatLng) -> String {
    url(&[
        ("api", "1".to_owned()),
        ("origin", coordinate(origin.lat, origin.lng)),
        ("destination", coordinate(destination.lat, destination.lng)),
        ("travelmode", "transit".to_owned()),
    ])
}

/// The walking link: the ends asked for (Google re-snaps them) and up to nine waypoints.
pub fn google_maps_walking_url(
    origin: LatLng,
    destination: LatLng,
    waypoints: &[Waypoint],
) -> String {
    let mut pairs = vec![
        ("api", "1".to_owned()),
        ("origin", coordinate(origin.lat, origin.lng)),
        ("destination", coordinate(destination.lat, destination.lng)),
        ("travelmode", "walking".to_owned()),
    ];
    if !waypoints.is_empty() {
        pairs.push((
            "waypoints",
            waypoints
                .iter()
                .take(MAX_WAYPOINTS)
                .map(|waypoint| coordinate(waypoint.lat, waypoint.lng))
                .collect::<Vec<_>>()
                .join("|"),
        ));
    }
    url(&pairs)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: LatLng = LatLng {
        lat: 40.712776,
        lng: -74.005974,
    };
    const DESTINATION: LatLng = LatLng {
        lat: 40.785091,
        lng: -73.968285,
    };

    // The cases of web/src/routing/google-maps.test.ts.
    #[test]
    fn a_walk_names_its_ends_and_its_waypoints() {
        let url = google_maps_walking_url(
            ORIGIN,
            DESTINATION,
            &[Waypoint {
                lat: 40.75,
                lng: -73.99,
            }],
        );
        assert_eq!(
            url,
            "https://www.google.com/maps/dir/?api=1&origin=40.712776%2C-74.005974&destination=40.785091%2C-73.968285&travelmode=walking&waypoints=40.750000%2C-73.990000"
        );
    }

    #[test]
    fn a_walk_without_waypoints_leaves_the_key_out_and_extras_are_dropped() {
        let bare = google_maps_walking_url(ORIGIN, DESTINATION, &[]);
        assert!(!bare.contains("waypoints"));
        let many: Vec<Waypoint> = (0..12)
            .map(|index| Waypoint {
                lat: 40.7 + f64::from(index) * 0.001,
                lng: -74.0,
            })
            .collect();
        let url = google_maps_walking_url(ORIGIN, DESTINATION, &many);
        assert_eq!(url.matches("%7C").count(), MAX_WAYPOINTS - 1);
    }

    #[test]
    fn a_ride_goes_by_transit_with_only_its_ends() {
        assert_eq!(
            google_maps_transit_url(ORIGIN, DESTINATION),
            "https://www.google.com/maps/dir/?api=1&origin=40.712776%2C-74.005974&destination=40.785091%2C-73.968285&travelmode=transit"
        );
    }
}
