//! The departure's fields on small built graphs and hand-made bakes: shade bins, sidewalk sheds, and
//! the pollen leaned by the wind.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Waker};

use crate::calendar::{LocalClock, civil_from_days, days_from_civil, utc_ms};
use crate::cost::Weights;
use crate::error::DecodeError;
use crate::graph::{Graph, GraphIdentity, TUNNEL_FLAG};
use crate::phenology::canopy_tau;
use crate::pollen::{
    PollenField, PollenIndex, PollenInputs, PollenSlot, PollenTable, PollenWind, SLOTS,
};
use crate::pollen_wind::{
    FAN_DEGREES, Mosaic, PlaneCache, TAP_METERS, Tail, TileLoader, Wind, mark_near, pixel_x,
    pixel_y, pixels_per_meter, upwind_offsets, walk_nodes, wind_applies, wind_rows, wind_rows_for,
    windy_byte,
};
use crate::router::{CityConfig, CityFeeds, PlanReply, Router, ShadeInputs, WindRequest};
use crate::search::{RouteResult, RouteStep};
use crate::shade::{ShadeBin, ShadeBins, ShadeField, decode_bin};
use crate::sheds::{
    DECK_HEIGHT_METERS, DEFAULT_DECK_DEPTH_METERS, MERGE_TOLERANCE_DAYS, MIN_DECK_DEPTH_METERS,
    SHED_OBLIQUE_FLOOR, ShedField, ShedHistory, shed_coverage, shed_day,
};
use crate::snap::{LatLng, Snap, haversine_meters};
use crate::sun::{declination_of, hour_angle_of, season_band, sun_position};
use crate::test_graph::{self, EdgeSpec, GraphSpec, KIND_RIDE, NodeSpec};

const DEGREES: f64 = std::f64::consts::PI / 180.0;
const NEW_YORK: (f64, f64) = (40.7128, -74.006);
const SAN_FRANCISCO: (f64, f64) = (37.7749, -122.4194);
const DAY_MS: f64 = 86_400_000.0;

fn utc_at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> f64 {
    utc_ms(days_from_civil(year, month, day)) + f64::from(hour * 3600 + minute * 60) * 1000.0
}

// The clock of a city that keeps UTC.
fn clock_of(epoch_ms: f64) -> LocalClock {
    let days = (epoch_ms / DAY_MS).floor();
    let (year, month, day) = civil_from_days(days as i64);
    LocalClock {
        year,
        month,
        day,
        seconds_of_day: ((epoch_ms - days * DAY_MS) / 1000.0) as u32,
        epoch_ms: epoch_ms as i64,
    }
}

fn assert_near(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} is not within {tolerance} of {expected}"
    );
}

// magic, u16 version, u16 pad, u32 edge count, then a building and a tree row, a byte per edge.
fn shade_bin_file(buildings: [u8; 4], trees: [u8; 4]) -> Vec<u8> {
    let mut bytes = b"SHDB".to_vec();
    bytes.extend(2_u16.to_le_bytes());
    bytes.extend([0, 0]);
    bytes.extend(4_u32.to_le_bytes());
    bytes.extend(buildings);
    bytes.extend(trees);
    bytes
}

// About 12:30 EDT: the sun well up over New York, the canopy in leaf.
fn july_midday() -> f64 {
    utc_at(2026, 7, 19, 16, 30)
}

// Bins 0 and 1 straddle the July sun's hour angle equally and bin 2 sits far off; edge 1 is under a
// crown in every bin. A 90 degree elevation makes each bin's intensity exactly 1.
fn shade_at(
    departure_ms: f64,
    tau: f64,
    edge_count: usize,
) -> Result<Option<ShadeField>, DecodeError> {
    let (lat, lng) = NEW_YORK;
    let (elevation, azimuth) = sun_position(july_midday(), lat, lng);
    let declination = declination_of(elevation, azimuth, lat);
    let hour_angle = hour_angle_of(elevation, azimuth, lat, declination);
    let bin = |index, offset: f64| ShadeBin {
        index,
        season: season_band(declination) as f64,
        hour_angle: hour_angle + offset,
        elevation: 90.0,
        azimuth,
    };
    let bins = ShadeBins {
        edge_count: 4,
        bins: vec![bin(0, 5.0), bin(1, -5.0), bin(2, 150.0)],
    };
    ShadeField::build(&bins, edge_count, departure_ms, NEW_YORK, tau, |index| {
        Ok(match index {
            0 => shade_bin_file([255, 0, 0, 0], [0, 255, 0, 0]),
            1 => shade_bin_file([255, 0, 128, 0], [0, 255, 0, 0]),
            _ => shade_bin_file([0; 4], [0, 255, 0, 0]),
        })
    })
}

fn midday_shade() -> ShadeField {
    let tau = canopy_tau(&clock_of(july_midday()), false);
    shade_at(july_midday(), tau, 4)
        .expect("the bake fits")
        .expect("the sun is up")
}

#[test]
fn a_shade_bin_decodes_to_its_two_occlusion_rows() {
    let bin = decode_bin(&shade_bin_file([255, 0, 0, 0], [0, 255, 0, 0])).expect("decodes");
    assert_eq!(bin.buildings, [255, 0, 0, 0]);
    assert_eq!(bin.trees, [0, 255, 0, 0]);
}

#[test]
fn shade_composites_both_occlusions_and_blends_the_nearest_bins() {
    let shade = midday_shade();
    // Per bin: -1 clamps to -127; in-leaf tau 0.814 gives -0.628 -> -80; half-shaded edge 2 -> -1.
    for (edge, expected) in [-127.0, -80.0, 63.0, 127.0].into_iter().enumerate() {
        assert_near(shade.attr_at(edge, 0.0), expected / 128.0, 1e-6);
    }
    assert_near(shade.max_abs(), 127.0 / 128.0, 1e-6);
    assert!(shade.max_abs() < 1.0);
}

#[test]
fn a_crown_out_of_leaf_lets_more_sun_through() {
    let winter = utc_at(2026, 1, 15, 17, 30);
    let leaf_off = shade_at(winter, canopy_tau(&clock_of(winter), false), 4)
        .expect("the bake fits")
        .expect("the sun is up");
    assert_near(midday_shade().attr_at(1, 0.0), -80.0 / 128.0, 1e-6);
    assert_near(leaf_off.attr_at(1, 0.0), 26.0 / 128.0, 1e-6);
}

#[test]
fn the_sun_advances_with_the_walk() {
    let shade = midday_shade();
    // The hour angle grows toward bin 0 as the walk goes on, so the blend shifts off bin 1.
    let at_start = shade.attr_at(2, 0.0);
    let an_hour_in = shade.attr_at(2, 3600.0);
    assert_near(at_start, 63.0 / 128.0, 1e-6);
    assert!(an_hour_in > at_start + 0.05);
    assert!(an_hour_in <= 127.0 / 128.0);
}

#[test]
fn a_walk_wholly_after_dark_has_no_shade_field() {
    // About 23:00 EDT, and dark for the whole four-hour schedule.
    let night = utc_at(2026, 7, 20, 3, 0);
    let (elevation, _) = sun_position(night, NEW_YORK.0, NEW_YORK.1);
    assert!(elevation <= 0.5);
    assert!(shade_at(night, 0.814, 4).expect("the bake fits").is_none());
}

#[test]
fn a_shade_bake_for_another_edge_count_is_refused() {
    assert!(shade_at(july_midday(), 0.814, 5).is_err());
}

// From the retired prototype's own records; the file carries the columns the core reads.
const KEY_SPACE: &str = "a362598948ca0eb3";
const OTHER_KEY_SPACE: &str = "0000000000000000";
const FIXTURE_SEEN: i64 = 3136;
const FIXTURE_RANKS: usize = 74;
const SHEDS_TSV: &str = concat!(
    "version\t1\n",
    "keySpace\ta362598948ca0eb3\n",
    "seen\t2034-10-02\n",
    "job\truns\tspans\n",
    "0\t2026-03-02..2026-03-09\t799820:1:4:47:117:42\n",
    "1\t2026-03-02..2026-03-09\t799832:1:0:82:170:0\n",
    "2\t2026-03-02..2026-03-10\t799835:4:6:92:255:40\n",
    "3\t2026-03-02..2026-03-15\t799781:2:3:0:23:22 799784:1:2:0:255:72 ",
    "799787:4:1:0:255:59 799790:3:0:46:255:0\n",
    "4\t2026-03-02..2026-03-15\t799886:3:3:89:255:71 799889:2:2:0:255:58 ",
    "799892:1:1:0:255:45 799895:4:0:14:255:0\n",
    "5\t2026-03-02..2026-03-16\t799862:3:4:227:255:49 799865:2:3:0:255:36 ",
    "799868:1:2:0:255:23 799871:4:1:205:255:73\n",
    "6\t2026-03-02..2026-05-10\t799835:4:6:0:213:40 799838:3:5:0:72:27\n",
    "7\t2026-03-02..2026-08-09\t800000:1:0:101:164:0\n",
    "8\t2026-03-02..2027-08-03\t799907:4:3:110:128:43\n",
    "9\t2026-03-02..\t799985:2:5:0:255:20 799988:1:4:0:255:70 799991:4:3:0:255:57\n",
    "10\t2026-03-02..2026-03-02\t799916:1:0:0:255:0 799919:4:6:0:255:54 ",
    "799922:3:5:0:255:41\n",
    "11\t2026-03-02..2026-03-02\t799913:2:1:18:144:80\n",
    "12\t2026-03-02..2026-03-02\t799859:4:5:120:156:62\n",
    "13\t2026-03-24..2027-03-23\t799832:1:0:82:170:0\n",
    "14\t2026-04-03..\t799880:1:5:0:68:34 799883:4:4:0:53:21\n",
    "15\t2026-05-13..2028-06-10\t799799:4:4:0:144:70 799802:3:3:0:255:57\n",
    "16\t2026-08-06..2027-08-05\t799898:3:6:63:92:19\n",
    "17\t2026-08-13..\t799805:2:2:0:29:44 799808:1:1:0:255:31 799811:4:0:0:215:0\n",
    "18\t2026-12-15..2028-01-30\t799982:3:6:202:255:33\n",
    "19\t2027-05-25..2028-05-22\t799925:2:4:79:255:28 799928:1:3:0:255:78 ",
    "799931:4:2:0:255:65 799934:3:1:0:255:52 799937:2:0:0:255:0 799940:1:6:0:255:26 ",
    "799943:4:5:0:255:76 799946:3:4:0:255:63 799949:2:3:0:255:50 799952:1:2:0:255:37 ",
    "799955:4:1:0:255:24 799958:3:0:0:255:0 799961:2:6:0:255:61 799964:1:5:0:255:48 ",
    "799967:4:4:0:255:35 799970:3:3:0:255:22 799973:2:2:219:255:72 ",
    "799976:1:1:0:255:59 799979:4:0:0:255:0\n",
    "20\t2027-09-28..2029-03-29\t799814:3:6:0:186:68\n",
    "21\t2028-02-11..2029-03-29\t799850:3:1:52:66:38\n",
    "22\t2028-07-01..2028-12-03\t799856:1:6:145:157:75\n",
    "23\t2028-11-05..2029-10-29\t799829:2:1:118:255:66\n",
    "24\t2029-06-03..2030-01-06\t799994:3:2:89:110:44\n",
    "25\t2029-09-07..2032-04-13\t799877:2:6:180:218:47\n",
    "26\t2030-01-20..2030-09-09\t799853:2:0:64:211:0\n",
    "27\t2030-06-18..2030-11-10\t799901:2:5:175:255:69 799904:1:4:0:245:56\n",
    "28\t2030-10-21..2031-10-17\t799823:4:3:170:253:29\n",
    "29\t2031-04-04..2032-08-08\t799844:1:3:0:202:64 799847:4:2:4:255:51\n",
    "30\t2031-08-18..2032-08-17\t799796:1:5:99:244:20\n",
    "31\t2032-01-19..2033-01-18\t799826:3:2:180:220:79\n",
    "32\t2032-06-26..2033-07-23\t799997:2:1:147:198:31\n",
    "33\t2032-11-17..2033-07-12\t799841:2:4:136:187:77\n",
    "34\t2033-05-17..2034-05-16\t799910:3:2:14:255:30\n",
    "35\t2033-10-18..2034-04-14\t799874:3:0:12:200:0\n",
    "36\t2034-05-13..2034-06-13\t799793:2:6:157:194:33\n",
    "37\t2034-10-01..\t799817:2:5:28:87:55\n",
);

// First day, last day (None while it stands), confidence, and spans as (rank, t0, t1) in 255ths.
type FixtureShed = (i64, Option<i64>, u8, &'static [(usize, u8, u8)]);
const SHEDS: [FixtureShed; 38] = [
    (0, Some(7), 198, &[(60, 47, 117)]),
    (0, Some(7), 208, &[(56, 82, 170)]),
    (0, Some(8), 201, &[(55, 92, 255)]),
    (
        0,
        Some(13),
        254,
        &[(70, 46, 255), (71, 0, 255), (72, 0, 255), (73, 0, 23)],
    ),
    (
        0,
        Some(13),
        181,
        &[(35, 14, 255), (36, 0, 255), (37, 0, 255), (38, 89, 255)],
    ),
    (
        0,
        Some(14),
        254,
        &[(43, 205, 255), (44, 0, 255), (45, 0, 255), (46, 227, 255)],
    ),
    (0, Some(69), 96, &[(54, 0, 72), (55, 0, 213)]),
    (0, Some(160), 237, &[(0, 101, 164)]),
    (0, Some(519), 209, &[(31, 110, 128)]),
    (0, None, 58, &[(3, 0, 255), (4, 0, 255), (5, 0, 255)]),
    (0, Some(0), 122, &[(26, 0, 255), (27, 0, 255), (28, 0, 255)]),
    (0, Some(0), 183, &[(29, 18, 144)]),
    (0, Some(0), 142, &[(47, 120, 156)]),
    (22, Some(386), 208, &[(56, 82, 170)]),
    (32, None, 146, &[(39, 0, 53), (40, 0, 68)]),
    (72, Some(831), 107, &[(66, 0, 255), (67, 0, 144)]),
    (157, Some(521), 254, &[(34, 63, 92)]),
    (164, None, 146, &[(63, 0, 215), (64, 0, 255), (65, 0, 29)]),
    (288, Some(699), 102, &[(6, 202, 255)]),
    (
        449,
        Some(812),
        90,
        &[
            (7, 0, 255),
            (8, 0, 255),
            (9, 219, 255),
            (10, 0, 255),
            (11, 0, 255),
            (12, 0, 255),
            (13, 0, 255),
            (14, 0, 255),
            (15, 0, 255),
            (16, 0, 255),
            (17, 0, 255),
            (18, 0, 255),
            (19, 0, 255),
            (20, 0, 255),
            (21, 0, 255),
            (22, 0, 255),
            (23, 0, 255),
            (24, 0, 255),
            (25, 79, 255),
        ],
    ),
    (575, Some(1123), 102, &[(62, 0, 186)]),
    (711, Some(1123), 209, &[(50, 52, 66)]),
    (852, Some(1007), 254, &[(48, 145, 157)]),
    (979, Some(1337), 114, &[(57, 118, 255)]),
    (1189, Some(1406), 146, &[(2, 89, 110)]),
    (1285, Some(2234), 210, &[(41, 180, 218)]),
    (1420, Some(1652), 129, &[(49, 64, 211)]),
    (1569, Some(1714), 195, &[(32, 0, 245), (33, 175, 255)]),
    (1694, Some(2055), 162, &[(59, 170, 253)]),
    (1859, Some(2351), 254, &[(51, 4, 255), (52, 0, 202)]),
    (1995, Some(2360), 189, &[(68, 99, 244)]),
    (2149, Some(2514), 228, &[(58, 180, 220)]),
    (2308, Some(2700), 126, &[(1, 147, 198)]),
    (2452, Some(2689), 121, &[(53, 136, 187)]),
    (2633, Some(2997), 171, &[(30, 14, 255)]),
    (2787, Some(2965), 254, &[(42, 12, 200)]),
    (2994, Some(3025), 254, &[(69, 157, 194)]),
    (3135, None, 150, &[(61, 28, 87)]),
];

// The prototype's own day scan: per day, each covered rank's share in 255ths.
const COVERAGE: [(i64, &[(usize, u32)]); 13] = [
    (
        0,
        &[
            (0, 63),
            (3, 255),
            (4, 255),
            (5, 255),
            (26, 255),
            (27, 255),
            (28, 255),
            (29, 126),
            (31, 18),
            (35, 241),
            (36, 255),
            (37, 255),
            (38, 166),
            (43, 50),
            (44, 255),
            (45, 255),
            (46, 28),
            (47, 36),
            (54, 72),
            (55, 255),
            (56, 88),
            (60, 70),
            (70, 209),
            (71, 255),
            (72, 255),
            (73, 23),
        ],
    ),
    (
        52,
        &[
            (0, 63),
            (3, 255),
            (4, 255),
            (5, 255),
            (31, 18),
            (39, 53),
            (40, 68),
            (54, 72),
            (55, 213),
            (56, 88),
        ],
    ),
    (
        157,
        &[
            (0, 63),
            (3, 255),
            (4, 255),
            (5, 255),
            (31, 18),
            (34, 29),
            (39, 53),
            (40, 68),
            (56, 88),
            (66, 255),
            (67, 144),
        ],
    ),
    (
        288,
        &[
            (3, 255),
            (4, 255),
            (5, 255),
            (6, 53),
            (31, 18),
            (34, 29),
            (39, 53),
            (40, 68),
            (56, 88),
            (63, 215),
            (64, 255),
            (65, 29),
            (66, 255),
            (67, 144),
        ],
    ),
    (
        575,
        &[
            (3, 255),
            (4, 255),
            (5, 255),
            (6, 53),
            (7, 255),
            (8, 255),
            (9, 36),
            (10, 255),
            (11, 255),
            (12, 255),
            (13, 255),
            (14, 255),
            (15, 255),
            (16, 255),
            (17, 255),
            (18, 255),
            (19, 255),
            (20, 255),
            (21, 255),
            (22, 255),
            (23, 255),
            (24, 255),
            (25, 176),
            (39, 53),
            (40, 68),
            (62, 186),
            (63, 215),
            (64, 255),
            (65, 29),
            (66, 255),
            (67, 144),
        ],
    ),
    (
        852,
        &[
            (3, 255),
            (4, 255),
            (5, 255),
            (39, 53),
            (40, 68),
            (48, 12),
            (50, 14),
            (62, 186),
            (63, 215),
            (64, 255),
            (65, 29),
        ],
    ),
    (
        1189,
        &[
            (2, 21),
            (3, 255),
            (4, 255),
            (5, 255),
            (39, 53),
            (40, 68),
            (57, 137),
            (63, 215),
            (64, 255),
            (65, 29),
        ],
    ),
    (
        1420,
        &[
            (3, 255),
            (4, 255),
            (5, 255),
            (39, 53),
            (40, 68),
            (41, 38),
            (49, 147),
            (63, 215),
            (64, 255),
            (65, 29),
        ],
    ),
    (
        1694,
        &[
            (3, 255),
            (4, 255),
            (5, 255),
            (32, 245),
            (33, 80),
            (39, 53),
            (40, 68),
            (41, 38),
            (59, 83),
            (63, 215),
            (64, 255),
            (65, 29),
        ],
    ),
    (
        1995,
        &[
            (3, 255),
            (4, 255),
            (5, 255),
            (39, 53),
            (40, 68),
            (41, 38),
            (51, 251),
            (52, 202),
            (59, 83),
            (63, 215),
            (64, 255),
            (65, 29),
            (68, 145),
        ],
    ),
    (
        2308,
        &[
            (1, 51),
            (3, 255),
            (4, 255),
            (5, 255),
            (39, 53),
            (40, 68),
            (51, 251),
            (52, 202),
            (58, 40),
            (63, 215),
            (64, 255),
            (65, 29),
            (68, 145),
        ],
    ),
    (
        2633,
        &[
            (1, 51),
            (3, 255),
            (4, 255),
            (5, 255),
            (30, 241),
            (39, 53),
            (40, 68),
            (53, 51),
            (63, 215),
            (64, 255),
            (65, 29),
        ],
    ),
    (
        2994,
        &[
            (3, 255),
            (4, 255),
            (5, 255),
            (30, 241),
            (39, 53),
            (40, 68),
            (63, 215),
            (64, 255),
            (65, 29),
            (69, 37),
        ],
    ),
];

// Descending and spread over sides and ordinals, so treating a key as a position fails.
fn durable(rank: usize) -> (u32, u8, u8) {
    (
        800_000 - 3 * rank as u32,
        1 + (rank % 4) as u8,
        (rank % 7) as u8,
    )
}

// Decimeters in the file; 0, unmeasured, for one rank in seven.
fn fixture_depth(rank: usize) -> f64 {
    if rank.is_multiple_of(7) {
        0.0
    } else {
        (18 + (rank * 13) % 63) as f64 / 10.0
    }
}

fn fixture_history() -> ShedHistory {
    ShedHistory::parse(SHEDS_TSV).expect("parses")
}

// Straight streets 111 m long from one corner in Midtown, edge `edge` running at
// `bearings[edge % len]` degrees; `place` puts each rank's durable key on an edge.
fn shed_graph(
    edge_count: usize,
    bearings: &[f64],
    key_hash: &str,
    place: impl Fn(usize) -> usize,
) -> Graph {
    let span = 0.001;
    let mut nodes = vec![NodeSpec::default()];
    let mut edges = Vec::new();
    for edge in 0..edge_count {
        let bearing = bearings[edge % bearings.len()] * DEGREES;
        nodes.push(NodeSpec {
            qx: (span * bearing.sin() / (40.75 * DEGREES).cos() / 1e-6).round() as i32,
            qy: (span * bearing.cos() / 1e-6).round() as i32,
            component: 0,
        });
        edges.push(EdgeSpec::walk(0, edge as u32 + 1, 111.0));
    }
    for rank in 0..FIXTURE_RANKS {
        let at = place(rank);
        if at < edge_count {
            let (source_id, side, ordinal) = durable(rank);
            edges[at].source_id = source_id;
            edges[at].side = side;
            edges[at].ordinal = ordinal;
        }
    }
    let spec = GraphSpec {
        origin_lng: -73.98,
        origin_lat: 40.75,
        nodes,
        edges,
        ..GraphSpec::default()
    };
    let identity = GraphIdentity {
        hash: String::new(),
        key_hash: key_hash.to_owned(),
    };
    Graph::decode(test_graph::encode(&spec), identity).expect("decodes")
}

fn named_graph(edge_count: usize) -> Graph {
    shed_graph(edge_count, &[0.0], KEY_SPACE, |rank| rank)
}

// Per edge: the share under a standing deck and the deck's mean measured depth.
fn coverage_on(graph: &Graph, history: &ShedHistory, day: i64) -> BTreeMap<usize, (f64, f64)> {
    shed_coverage(graph, history, day)
        .into_iter()
        .map(|(edge, covered, depth)| (edge, (covered, depth)))
        .collect()
}

fn standing_on(day: i64) -> impl Iterator<Item = &'static FixtureShed> {
    SHEDS
        .iter()
        .filter(move |(first, close, _, _)| *first <= day && close.is_none_or(|close| close >= day))
}

// Per rank: the standing spans' summed share, unclamped.
fn summed_share(day: i64) -> BTreeMap<usize, f64> {
    let mut sums = BTreeMap::new();
    for (_, _, _, spans) in standing_on(day) {
        for &(rank, t0, t1) in *spans {
            *sums.entry(rank).or_insert(0.0) += f64::from(t1 - t0) / 255.0;
        }
    }
    sums
}

fn probe_days() -> Vec<i64> {
    let mut days = vec![FIXTURE_SEEN + 1, FIXTURE_SEEN + 400];
    for (first, close, _, _) in &SHEDS {
        days.extend([first - 1, *first, first + 1]);
        if let Some(close) = close {
            days.extend([close - 1, *close, close + 1]);
        }
    }
    days.sort_unstable();
    days.dedup();
    days
}

// The shed epoch is 2026-03-02.
fn clock_on_shed_day(day: i64) -> LocalClock {
    clock_of(utc_ms(days_from_civil(2026, 3, 2) + day) + 12.0 * 3600.0 * 1000.0)
}

#[test]
fn every_probed_day_covers_what_the_standing_records_cover() {
    let graph = named_graph(FIXTURE_RANKS);
    let history = fixture_history();
    for day in probe_days() {
        let coverage = coverage_on(&graph, &history, day);
        let sums = summed_share(day);
        assert_eq!(
            coverage.keys().collect::<Vec<_>>(),
            sums.keys().collect::<Vec<_>>(),
            "day {day}"
        );
        for (rank, sum) in sums {
            assert_near(coverage[&rank].0, sum.min(1.0), 1e-12);
        }
    }
}

#[test]
fn coverage_matches_the_prototypes_own_day_scan() {
    let graph = named_graph(FIXTURE_RANKS);
    let history = fixture_history();
    for (day, expected) in COVERAGE {
        let coverage = coverage_on(&graph, &history, day);
        assert_eq!(coverage.len(), expected.len(), "day {day}");
        for &(rank, share) in expected {
            assert_near(coverage[&rank].0, f64::from(share) / 255.0, 1e-10);
        }
    }
}

#[test]
fn an_edges_depth_is_its_spans_own_weighted_by_the_length_they_cover() {
    let graph = named_graph(FIXTURE_RANKS);
    let history = fixture_history();
    let mut shared = 0;
    for (day, _) in COVERAGE {
        let coverage = coverage_on(&graph, &history, day);
        let mut weighted: BTreeMap<usize, (f64, f64)> = BTreeMap::new();
        for (_, _, _, spans) in standing_on(day) {
            for &(rank, t0, t1) in *spans {
                let along = f64::from(t1 - t0) / 255.0;
                if fixture_depth(rank) > 0.0 {
                    let entry = weighted.entry(rank).or_insert((0.0, 0.0));
                    entry.0 += along;
                    entry.1 += along * fixture_depth(rank);
                }
            }
        }
        for (rank, (covered, total)) in weighted {
            shared += usize::from(covered > 1.0);
            assert_near(coverage[&rank].1, total / covered, 1e-10);
        }
    }
    assert!(shared > 0, "no edge ever carried two sheds' depths at once");
}

#[test]
fn concurrent_sheds_on_one_edge_clamp_at_full_coverage() {
    let graph = named_graph(FIXTURE_RANKS);
    let history = fixture_history();
    let mut clamped = 0;
    for (day, _) in COVERAGE {
        let coverage = coverage_on(&graph, &history, day);
        for (rank, sum) in summed_share(day) {
            if sum > 1.0 {
                assert_eq!(coverage[&rank].0, 1.0);
                clamped += 1;
            }
        }
    }
    assert!(clamped > 0);
}

#[test]
fn a_doubtful_placement_covers_its_edge_like_any_other() {
    let graph = named_graph(FIXTURE_RANKS);
    let history = fixture_history();
    let mut doubted = 0;
    for (day, _) in COVERAGE {
        let coverage = coverage_on(&graph, &history, day);
        for (_, _, confidence, spans) in standing_on(day) {
            if f64::from(*confidence) / 255.0 < 0.4 {
                doubted += 1;
                for &(rank, t0, t1) in *spans {
                    let share = (f64::from(t1 - t0) / 255.0).min(1.0);
                    assert!(coverage[&rank].0 >= share - 1e-12);
                }
            }
        }
    }
    assert!(doubted > 0);
}

// Day numbers from the shed epoch; the file was last seen on day 100.
fn one_job(runs: &str) -> ShedHistory {
    let iso = |day: i64| {
        let (year, month, date) = civil_from_days(days_from_civil(2026, 3, 2) + day);
        format!("{year:04}-{month:02}-{date:02}")
    };
    let dated: String = runs
        .split(',')
        .map(|run| {
            let (first, last) = run.split_once("..").expect("a run");
            let last = if last.is_empty() {
                String::new()
            } else {
                iso(last.parse().expect("a day"))
            };
            format!("{}..{last}", iso(first.parse().expect("a day")))
        })
        .collect::<Vec<_>>()
        .join(",");
    let (source_id, side, ordinal) = durable(0);
    ShedHistory::parse(&format!(
        "version\t1\nkeySpace\t{KEY_SPACE}\nseen\t{}\njob\truns\tspans\n1\t{dated}\t{source_id}:{side}:{ordinal}:0:255:30\n",
        iso(100)
    ))
    .expect("parses")
}

fn stands(history: &ShedHistory, day: i64) -> bool {
    !shed_coverage(&named_graph(1), history, day).is_empty()
}

#[test]
fn a_renewal_gap_of_up_to_a_fortnight_is_one_shed() {
    let short = one_job(&format!("10..20,{}..40", 20 + MERGE_TOLERANCE_DAYS));
    let long = one_job(&format!("10..20,{}..40", 21 + MERGE_TOLERANCE_DAYS));
    assert!(stands(&short, 25));
    assert!(!stands(&long, 25));
    assert!(stands(&long, 20));
    assert!(stands(&long, 35));
}

#[test]
fn a_shed_seen_within_a_fortnight_of_the_file_stands_on_every_later_day() {
    let open = one_job("10..");
    let lapsing = one_job(&format!("10..{}", 101 - MERGE_TOLERANCE_DAYS));
    let closed = one_job(&format!("10..{}", 100 - MERGE_TOLERANCE_DAYS));
    for day in [100, 101, 1000] {
        assert!(stands(&open, day));
        assert!(stands(&lapsing, day));
        assert!(!stands(&closed, day));
    }
    assert!(stands(&closed, 100 - MERGE_TOLERANCE_DAYS));
    assert!(!stands(&open, 9));
}

// Reversing the edge order is as thorough a renumbering as there is.
#[test]
fn a_shed_lands_on_the_same_street_after_a_rebuild_renumbers_every_edge() {
    let graph = named_graph(FIXTURE_RANKS);
    let rebuilt = shed_graph(FIXTURE_RANKS, &[0.0], KEY_SPACE, |rank| {
        FIXTURE_RANKS - 1 - rank
    });
    let history = fixture_history();
    let mut moved = 0;
    for day in probe_days() {
        let before = coverage_on(&graph, &history, day);
        let after = coverage_on(&rebuilt, &history, day);
        assert_eq!(after.len(), before.len());
        for (edge, deck) in before {
            assert_eq!(after.get(&(FIXTURE_RANKS - 1 - edge)), Some(&deck));
            moved += 1;
        }
    }
    assert!(moved > 0);
}

// Wrong-but-invisible scaffolding is worse than a blank map.
#[test]
fn a_graph_the_file_was_not_placed_against_gets_no_decks() {
    let other = || shed_graph(FIXTURE_RANKS, &[0.0], OTHER_KEY_SPACE, |rank| rank);
    let clock = clock_on_shed_day(0);
    let refused = ShedField::build(&other(), Some(&fixture_history()), &clock, false);
    assert!(refused.is_err_and(|error| error.to_string().contains(KEY_SPACE)));

    let feeds = CityFeeds {
        sheds: Some(fixture_history()),
        ..CityFeeds::default()
    };
    let mut router = Router::new(other(), CityConfig::default(), feeds);
    let shelter = Weights {
        shelter: 1.0,
        ..sidewalk_weights()
    };
    assert!(router.prepare(&clock, &shelter).sheds.is_some());
    let sheds = router.fields().sheds.as_ref().expect("a canopy-only field");
    assert_eq!(sheds.max_coverage(), 0.0);
    assert!((0..FIXTURE_RANKS).all(|edge| sheds.coverage(edge) == 0.0));
}

#[test]
fn the_field_holds_the_days_coverage_below_one_and_a_buildable_depth() {
    let (day, expected) = COVERAGE[COVERAGE.len() - 1];
    // Cut short of the day's highest edge, so a span with no edge on this graph is dropped.
    let highest = expected[expected.len() - 1].0;
    let cut = named_graph(highest);
    let field = ShedField::build(
        &cut,
        Some(&fixture_history()),
        &clock_on_shed_day(day),
        false,
    )
    .expect("builds");
    assert!(field.max_coverage() < 1.0);
    let mut full = 0;
    for (edge, (covered, depth)) in
        coverage_on(&named_graph(FIXTURE_RANKS), &fixture_history(), day)
    {
        if edge >= highest {
            continue;
        }
        // The 254 ceiling keeps a discount factor positive.
        let byte = (covered * 255.0).round().min(254.0);
        assert_eq!(field.coverage(edge), byte / 255.0);
        full += usize::from(covered == 1.0);
        // Unmeasured reads the fallback, and measured-under-buildable reads the floor.
        let buildable = MIN_DECK_DEPTH_METERS.max(if depth > 0.0 {
            depth
        } else {
            DEFAULT_DECK_DEPTH_METERS
        });
        assert_near(field.depth[&edge].0, buildable, 1e-5);
    }
    assert!(full > 0);
}

#[test]
fn a_city_with_no_shed_file_has_no_decks() {
    let graph = named_graph(FIXTURE_RANKS);
    let field = ShedField::build(&graph, None, &clock_on_shed_day(0), false).expect("builds");
    assert_eq!(field.max_coverage(), 0.0);
}

#[test]
fn a_departure_maps_to_its_own_local_calendar_day() {
    let on = |month, day, seconds_of_day| {
        shed_day(&LocalClock {
            year: 2026,
            month,
            day,
            seconds_of_day,
            epoch_ms: 0,
        })
    };
    assert_eq!(on(3, 2, 23 * 3600 + 59 * 60), 0);
    assert_eq!(on(3, 6, 0), 4);
    assert_eq!(on(10, 24, 12 * 3600), 236);
}

const NORTH_SOUTH: usize = 0;
const EAST_WEST: usize = 1;
const NARROW_METERS: f64 = 2.5;
const WIDE_METERS: f64 = 6.0;

// A north-south street (edge 0) and an east-west one (edge 1), decked from the epoch on as far
// along as `t1` 255ths of each, `depth` meters across.
fn decks(t1: [u8; 2], depth: f64, departure_ms: f64) -> ShedField {
    let graph = shed_graph(2, &[0.0, 90.0], KEY_SPACE, |rank| rank);
    let spans: Vec<String> = (0..2)
        .filter(|&edge| t1[edge] > 0)
        .map(|edge| {
            let (source_id, side, ordinal) = durable(edge);
            format!(
                "{source_id}:{side}:{ordinal}:0:{}:{}",
                t1[edge],
                (depth * 10.0).round()
            )
        })
        .collect();
    let history = ShedHistory::parse(&format!(
        "version\t1\nkeySpace\t{KEY_SPACE}\nseen\t2026-03-02\njob\truns\tspans\n1\t2026-03-02..\t{}\n",
        spans.join(" ")
    ))
    .expect("parses");
    let mut field =
        ShedField::build(&graph, Some(&history), &clock_of(departure_ms), false).expect("builds");
    field.aim(departure_ms, NEW_YORK);
    field
}

fn two_streets(departure_ms: f64, depth: f64) -> ShedField {
    decks([255, 255], depth, departure_ms)
}

// Times the byte's coverage, since a fully decked edge quantizes to 254/255.
fn expected_share(departure_ms: f64, bearing_deg: f64, covered: f64, depth: f64) -> f64 {
    let (elevation, azimuth) = sun_position(departure_ms, NEW_YORK.0, NEW_YORK.1);
    let translate = DECK_HEIGHT_METERS / (elevation * DEGREES).tan();
    let across = translate * ((azimuth - bearing_deg) * DEGREES).sin().abs();
    let share = SHED_OBLIQUE_FLOOR.max(1.0 - across / depth);
    (covered * 255.0).round().min(254.0) / 255.0 * share
}

fn full_share(departure_ms: f64, bearing_deg: f64) -> f64 {
    expected_share(departure_ms, bearing_deg, 1.0, DEFAULT_DECK_DEPTH_METERS)
}

#[test]
fn a_sun_along_a_street_leaves_it_shaded_and_one_across_it_does_not() {
    // 09:00 EDT in July: a 36 degree sun almost due east, along one street and across the other.
    let morning = utc_at(2026, 7, 15, 13, 0);
    let field = two_streets(morning, DEFAULT_DECK_DEPTH_METERS);
    let along = field.shade(EAST_WEST, 0.0);
    let across = field.shade(NORTH_SOUTH, 0.0);
    assert_near(along, full_share(morning, 90.0), 1e-6);
    assert_near(across, full_share(morning, 0.0), 1e-6);
    assert!(along > 0.9);
    assert_near(across, SHED_OBLIQUE_FLOOR, 0.005);
}

#[test]
fn the_suns_angle_to_the_street_outranks_its_elevation() {
    // Solar noon, a 71 degree sun due south: higher, yet the east-west street is less shaded.
    let noon = utc_at(2026, 7, 15, 17, 0);
    let high_sun = two_streets(noon, DEFAULT_DECK_DEPTH_METERS);
    let morning = two_streets(utc_at(2026, 7, 15, 13, 0), DEFAULT_DECK_DEPTH_METERS);
    assert!(high_sun.shade(NORTH_SOUTH, 0.0) > 0.98);
    assert_near(high_sun.shade(EAST_WEST, 0.0), full_share(noon, 90.0), 1e-6);
    assert!(high_sun.shade(EAST_WEST, 0.0) < morning.shade(EAST_WEST, 0.0));
}

#[test]
fn the_shaded_share_follows_the_sun_down_and_never_exceeds_the_coverage() {
    for (edge, bearing) in [(NORTH_SOUTH, 0.0), (EAST_WEST, 90.0)] {
        let mut previous = f64::INFINITY;
        for hour in 17..=23 {
            let departure = utc_at(2026, 7, 15, hour, 0);
            let share = two_streets(departure, DEFAULT_DECK_DEPTH_METERS).shade(edge, 0.0);
            assert_near(share, full_share(departure, bearing), 1e-6);
            assert!(share < 1.0);
            assert!(share > 0.9 * SHED_OBLIQUE_FLOOR);
            if edge == NORTH_SOUTH {
                assert!(share <= previous + 1e-12);
                previous = share;
            }
        }
    }
}

#[test]
fn a_deeper_deck_holds_its_shade_to_a_lower_sun() {
    let noon = utc_at(2026, 7, 15, 17, 0);
    let narrow = two_streets(noon, NARROW_METERS).shade(EAST_WEST, 0.0);
    let wide = two_streets(noon, WIDE_METERS).shade(EAST_WEST, 0.0);
    assert_near(narrow, expected_share(noon, 90.0, 1.0, NARROW_METERS), 1e-6);
    assert_near(wide, expected_share(noon, 90.0, 1.0, WIDE_METERS), 1e-6);
    assert!(wide > narrow + 0.2);
}

#[test]
fn a_half_decked_edge_shades_half_as_much_and_a_bare_one_none() {
    let noon = utc_at(2026, 7, 15, 17, 0);
    let field = decks([128, 0], DEFAULT_DECK_DEPTH_METERS, noon);
    let half = expected_share(noon, 0.0, 0.5, DEFAULT_DECK_DEPTH_METERS);
    assert_near(field.shade(NORTH_SOUTH, 0.0), half, 1e-6);
    assert_eq!(field.shade(EAST_WEST, 0.0), 0.0);
}

#[test]
fn the_sun_keeps_moving_as_the_walk_does() {
    // 09:00 EDT, the sun still climbing.
    let morning = utc_at(2026, 7, 15, 13, 0);
    let field = two_streets(morning, DEFAULT_DECK_DEPTH_METERS);
    let later = morning + 3.0 * 3600.0 * 1000.0;
    let three_hours_in = field.shade(EAST_WEST, 3.0 * 3600.0);
    assert_near(three_hours_in, full_share(later, 90.0), 0.005);
    assert!(three_hours_in < field.shade(EAST_WEST, 0.0));
}

#[test]
fn re_aiming_the_sun_moves_the_shade_without_rebuilding_the_decks() {
    let noon = utc_at(2026, 7, 15, 17, 0);
    let mut field = two_streets(utc_at(2026, 7, 15, 13, 0), DEFAULT_DECK_DEPTH_METERS);
    let coverage = [field.coverage(0), field.coverage(1)];
    let depth = field.depth.clone();
    field.aim(noon, NEW_YORK);
    assert_eq!([field.coverage(0), field.coverage(1)], coverage);
    assert_eq!(field.depth, depth);
    assert_near(field.shade(NORTH_SOUTH, 0.0), full_share(noon, 0.0), 1e-6);
    assert_near(field.shade(EAST_WEST, 0.0), full_share(noon, 90.0), 1e-6);
}

#[test]
fn the_sun_is_aimed_over_the_city_the_field_serves() {
    let noon = utc_at(2026, 7, 15, 19, 0);
    let mut field = two_streets(noon, DEFAULT_DECK_DEPTH_METERS);
    field.aim(noon, SAN_FRANCISCO);
    let west = field.shade(NORTH_SOUTH, 0.0);
    field.aim(noon, NEW_YORK);
    assert!((field.shade(NORTH_SOUTH, 0.0) - west).abs() >= 0.0005);
}

const METER: f64 = 1.0 / 111_320.0;
const TILE: usize = 256;
const WORLD: f64 = (TILE << 14) as f64;
// The z14 tile whose top-left corner is (0, 0).
const ORIGIN_TILE: i64 = 1 << 13;
const EAST: Wind = Wind {
    from_deg: 90.0,
    speed: 6.0,
};
const WEST: Wind = Wind {
    from_deg: 270.0,
    speed: 6.0,
};
const NORTH: Wind = Wind {
    from_deg: 0.0,
    speed: 6.0,
};
const SOUTH: Wind = Wind {
    from_deg: 180.0,
    speed: 6.0,
};
const CALM: Wind = Wind {
    from_deg: 0.0,
    speed: 0.5,
};

fn lng_of(pixel: f64) -> f64 {
    (pixel / WORLD) * 360.0 - 180.0
}

fn lat_of(pixel: f64) -> f64 {
    let mercator = std::f64::consts::PI * (1.0 - (2.0 * pixel) / WORLD);
    mercator.sinh().atan() / DEGREES
}

// Each pixel center of a tile, as (lat, lng).
fn pixel_centers(tile_x: i64, tile_y: i64) -> impl Iterator<Item = (f64, f64)> {
    (0..TILE * TILE).map(move |pixel| {
        let (row, column) = (pixel / TILE, pixel % TILE);
        (
            lat_of((tile_y * TILE as i64) as f64 + row as f64 + 0.5),
            lng_of((tile_x * TILE as i64) as f64 + column as f64 + 0.5),
        )
    })
}

// The tiles around (0, 0) holding `value(lat, lng)` at each pixel center.
fn mosaic_of(value: impl Fn(f64, f64) -> f64) -> Mosaic {
    let mut planes = Vec::new();
    for tile_x in ORIGIN_TILE - 2..=ORIGIN_TILE + 2 {
        for tile_y in ORIGIN_TILE - 2..=ORIGIN_TILE + 2 {
            let plane: Vec<f32> = pixel_centers(tile_x, tile_y)
                .map(|(lat, lng)| value(lat, lng) as f32)
                .collect();
            planes.push(((tile_x, tile_y), Some(Arc::new(plane))));
        }
    }
    Mosaic::new(&planes)
}

// Layer 0's red channel at full wherever `inside(meters north, meters east)` of (0, 0).
fn loader_of(
    inside: impl Fn(f64, f64) -> bool,
) -> impl FnMut(usize, i64, i64) -> Result<Option<Vec<u8>>, DecodeError> {
    move |layer, tile_x, tile_y| {
        let mut rgba = vec![0; TILE * TILE * 4];
        if layer == 0 {
            for (pixel, (lat, lng)) in pixel_centers(tile_x, tile_y).enumerate() {
                if inside(lat / METER, lng / METER) {
                    rgba[pixel * 4] = 255;
                }
            }
        }
        Ok(Some(rgba))
    }
}

fn windy(mosaic: &Mosaic, xs: &[f64], ys: &[f64], wind: Wind) -> u8 {
    let offsets = upwind_offsets(&wind);
    windy_byte(
        mosaic,
        &Tail::new(),
        (xs, ys),
        &wind,
        pixels_per_meter(0.0),
        &offsets,
    )
}

#[test]
fn a_uniform_field_gives_every_edge_its_core_value_in_any_wind() {
    let mosaic = mosaic_of(|_, _| 0.4);
    let (xs, ys) = ([pixel_x(0.0)], [pixel_y(0.0)]);
    let calm = windy(&mosaic, &xs, &ys, CALM);
    assert_eq!(calm, 204);
    let oblique = Wind {
        from_deg: 33.0,
        speed: 3.0,
    };
    for wind in [EAST, WEST, NORTH, oblique] {
        assert_eq!(windy(&mosaic, &xs, &ys, wind), calm);
    }
}

#[test]
fn calm_air_is_the_mean_of_the_core_along_the_edge() {
    let mosaic = mosaic_of(|_, lng| 0_f64.max(0.3 + lng * 100.0));
    let xs: Vec<f64> = (0..4)
        .map(|step| pixel_x(f64::from(step) * 5.0 * METER))
        .collect();
    let ys = [pixel_y(0.0); 4];
    let sum: f64 = xs.iter().map(|&x| mosaic.read(x, ys[0])).sum();
    let expected = (255.0 * (sum / 4.0 / 0.5).min(1.0)).round() as u8;
    assert_eq!(windy(&mosaic, &xs, &ys, CALM), expected);
}

#[test]
fn pollen_upwind_of_a_street_reaches_it_by_the_tails_formula() {
    // A band of trees 50 to 80 m east of a street at (0, 0).
    let mosaic =
        mosaic_of(|_, lng| f64::from(u8::from((50.0 * METER..=80.0 * METER).contains(&lng))));
    let (xs, ys) = ([pixel_x(0.0)], [pixel_y(0.0)]);
    let calm = windy(&mosaic, &xs, &ys, CALM);
    let east = windy(&mosaic, &xs, &ys, EAST);
    assert!(east > calm);
    assert!(windy(&mosaic, &xs, &ys, WEST) <= calm);
    let tail = Tail::new();
    let per_meter = pixels_per_meter(0.0);
    let mut gathered = 0.0;
    for (tap, meters) in TAP_METERS.into_iter().enumerate() {
        let mut fanned = 0.0;
        for turn in [0.0, FAN_DEGREES, -FAN_DEGREES] {
            let toward_east = meters * (turn * DEGREES).cos();
            let toward_north = meters * (turn * DEGREES).sin();
            fanned += mosaic.read(
                xs[0] + toward_east * per_meter,
                ys[0] - toward_north * per_meter,
            );
        }
        gathered += tail.weights[tap] * fanned / 3.0;
    }
    let by_hand = mosaic.read(xs[0], ys[0]) * (1.0 - tail.carried) + gathered;
    assert_eq!(east, (255.0 * (by_hand / 0.5).min(1.0)).round() as u8);
}

// Nodes at (meters north, meters east) of (0, 0), each edge as long as the line between its ends.
fn graph_at(nodes: &[(f64, f64)], mut edges: Vec<EdgeSpec>) -> Graph {
    let quantized: Vec<NodeSpec> = nodes
        .iter()
        .map(|&(north, east)| NodeSpec {
            qx: (east * METER / 1e-6).round() as i32,
            qy: (north * METER / 1e-6).round() as i32,
            component: 0,
        })
        .collect();
    for edge in &mut edges {
        let (from, to) = (quantized[edge.a as usize], quantized[edge.b as usize]);
        edge.length = haversine_meters(
            f64::from(from.qy) * 1e-6,
            f64::from(from.qx) * 1e-6,
            f64::from(to.qy) * 1e-6,
            f64::from(to.qx) * 1e-6,
        ) as f32;
    }
    test_graph::build(&GraphSpec {
        origin_lng: 0.0,
        origin_lat: 0.0,
        nodes: quantized,
        edges,
        ..GraphSpec::default()
    })
}

fn walk(a: u32, b: u32) -> EdgeSpec {
    EdgeSpec::walk(a, b, 0.0)
}

fn tunnel(a: u32, b: u32) -> EdgeSpec {
    EdgeSpec {
        flags: TUNNEL_FLAG,
        ..walk(a, b)
    }
}

fn snap_at(graph: &Graph, node: usize, edge: usize) -> Snap {
    Snap {
        edge,
        meters_from_a: if graph.node_a(edge) == node {
            0.0
        } else {
            graph.length(edge)
        },
        point: LatLng {
            lat: graph.node_lat(node),
            lng: graph.node_lng(node),
        },
        distance_meters: 0.0,
        component: 0,
    }
}

fn sidewalk_weights() -> Weights {
    Weights {
        allow_sheds: true,
        allow_transit: true,
        allow_crossings: true,
        ..Weights::default()
    }
}

fn pollen_weights() -> Weights {
    Weights {
        pollen: 5.0,
        ..sidewalk_weights()
    }
}

#[test]
fn near_is_walking_network_distance_and_rides_and_tunnels_carry_no_wind() {
    // Nodes every 100 m east; 31 is 400 m east and 100 m north, 32 100 m north of node 0 but 900 m
    // away by the network, 33 beyond it, 34 and 35 past a ride.
    let mut nodes: Vec<(f64, f64)> = (0..=30)
        .map(|step| (0.0, f64::from(step) * 100.0))
        .collect();
    nodes.extend([
        (100.0, 400.0),
        (100.0, 0.0),
        (100.0, -100.0),
        (-300.0, 0.0),
        (-300.0, 100.0),
    ]);
    let mut edges: Vec<EdgeSpec> = (0..30).map(|step| walk(step, step + 1)).collect();
    edges.extend([walk(4, 31), walk(31, 32), walk(32, 33)]);
    edges.push(EdgeSpec {
        kind: KIND_RIDE,
        duration_seconds: 60,
        ..walk(0, 34)
    });
    edges.extend([walk(34, 35), tunnel(1, 2)]);
    let graph = graph_at(&nodes, edges);
    let mut near = vec![0; graph.edge_count()];
    mark_near(&graph, &[0], 600.0, &mut near);
    assert_eq!(near[4], 1, "400 to 500 m");
    assert_eq!(near[5], 1, "its near end 500 m away");
    assert_eq!(near[7], 0, "700 m away");
    assert_eq!(near[32], 0, "100 m as the crow flies, 900 m by the network");
    assert_eq!(near[34], 0, "only a ride reaches it");
    assert_eq!(near[33], 0, "the ride itself");
    assert_eq!(near[35], 0, "a tunnel");

    let mut router = Router::new(graph, CityConfig::default(), CityFeeds::default());
    let (start, dest) = (snap_at(router.graph(), 0, 0), snap_at(router.graph(), 2, 1));
    let mut ride = router
        .search(&start, &dest, &sidewalk_weights())
        .expect("a route");
    ride.steps = vec![RouteStep {
        edge: 33,
        ..ride.steps[0].clone()
    }];
    assert!(walk_nodes(router.graph(), [&ride]).is_empty());
}

#[test]
fn hours_with_the_same_wind_share_a_row_and_calm_or_unknown_hours_read_the_core() {
    assert_eq!(
        wind_rows_for(&[Some(EAST), Some(EAST), None]),
        (vec![EAST], vec![Some(0), Some(0), None])
    );
    assert_eq!(
        wind_rows_for(&[Some(CALM), Some(WEST), Some(EAST)]).1,
        vec![None, Some(0), Some(1)]
    );
    let field = PollenField {
        row: vec![10],
        levels: [0.0; SLOTS],
        layers: Vec::new(),
        wind: Some(PollenWind {
            rows: vec![vec![200]],
            hour_row: vec![None, Some(0), Some(0)],
            depart_ms: utc_at(2027, 5, 8, 12, 40),
        }),
    };
    assert_eq!(field.attr_at(0, 0.0), 10.0 / 255.0);
    // Twenty minutes in, the walk is in the next hour and its wind.
    assert_eq!(field.attr_at(0, 20.0 * 60.0 + 1.0), 200.0 / 255.0);
    assert_eq!(field.attr_at(0, 5.0 * 3600.0), 200.0 / 255.0);
}

#[test]
fn no_wind_calm_air_or_no_pollen_weight_leaves_the_plan_on_the_core() {
    let field = PollenField {
        row: vec![0],
        levels: [0.0; SLOTS],
        layers: Vec::new(),
        wind: None,
    };
    let priced = pollen_weights();
    assert!(wind_applies(
        Some(&field),
        &priced,
        &[Some(EAST), None, None]
    ));
    assert!(!wind_applies(Some(&field), &priced, &[]));
    assert!(!wind_applies(
        Some(&field),
        &priced,
        &[None, Some(CALM), None]
    ));
    assert!(!wind_applies(
        Some(&field),
        &sidewalk_weights(),
        &[Some(EAST); 3]
    ));
    assert!(!wind_applies(None, &priced, &[Some(EAST); 3]));
}

// The day's pollen is slot 0 alone at full flower, with nothing on any edge's round core.
fn pollen_inputs(edge_count: usize) -> PollenInputs {
    let mut row = b"PLNE".to_vec();
    row.extend(1_u16.to_le_bytes());
    row.extend([0, 0]);
    row.extend((edge_count as u32).to_le_bytes());
    row.extend(vec![0; edge_count]);
    PollenInputs {
        table: PollenTable {
            slots: vec![PollenSlot {
                slot: 0,
                key: "oak".to_owned(),
                common: "Oak".to_owned(),
                // May 8, the day the walks below leave, is its peak.
                typical: [118.0, 128.0, 138.0],
                mix: 0.0,
                color: 0,
            }],
            unnamed_weight: 0.0,
        },
        feed: None,
        index: PollenIndex {
            edge_count,
            max_byte: vec![1],
        },
        rows: BTreeMap::from([(0, row)]),
    }
}

fn pollen_router(graph: Graph) -> Router {
    let feeds = CityFeeds {
        pollen: Some(pollen_inputs(graph.edge_count())),
        ..CityFeeds::default()
    };
    Router::new(graph, CityConfig::default(), feeds)
}

fn noon() -> f64 {
    utc_at(2027, 5, 8, 12, 0)
}

fn plan_on(
    router: &mut Router,
    (start, dest): (&Snap, &Snap),
    departure_ms: f64,
    weights: &Weights,
    winds: &[Option<Wind>],
    load: &mut TileLoader,
) -> PlanReply {
    let request = WindRequest { winds, load };
    router.plan(start, dest, &clock_of(departure_ms), weights, Some(request))
}

// Two ways from node 0 to node 3: a short one 200 m north and a long one 320 m south, with a band
// of trees 60 m beyond each.
const UPPER: f64 = 200.0;
const LOWER: f64 = -320.0;

fn fork_graph() -> Graph {
    graph_at(
        &[
            (0.0, 0.0),
            (UPPER, 100.0),
            (UPPER, 500.0),
            (0.0, 600.0),
            (LOWER, 100.0),
            (LOWER, 500.0),
            (0.0, -50.0),
            (0.0, 650.0),
        ],
        vec![
            walk(6, 0),
            walk(0, 1),
            walk(1, 2),
            walk(2, 3),
            walk(0, 4),
            walk(4, 5),
            walk(5, 3),
            walk(3, 7),
        ],
    )
}

fn in_a_band(north: f64, east: f64) -> bool {
    (50.0..=550.0).contains(&east)
        && ((north - (UPPER + 60.0)).abs() <= 15.0 || (north - (LOWER - 60.0)).abs() <= 15.0)
}

struct Fork {
    router: Router,
    start: Snap,
    dest: Snap,
}

impl Fork {
    fn new() -> Self {
        let graph = fork_graph();
        let (start, dest) = (snap_at(&graph, 0, 0), snap_at(&graph, 3, 7));
        Self {
            router: pollen_router(graph),
            start,
            dest,
        }
    }

    fn plan(&mut self, departure_ms: f64, winds: &[Option<Wind>]) -> PlanReply {
        let mut load = loader_of(in_a_band);
        let ends = (&self.start, &self.dest);
        plan_on(
            &mut self.router,
            ends,
            departure_ms,
            &pollen_weights(),
            winds,
            &mut load,
        )
    }

    // The full-weight route on the field the plan left: the lens's own first choice.
    fn takes_upper(&mut self) -> bool {
        self.router
            .search(&self.start, &self.dest, &pollen_weights())
            .is_some_and(|route| route.steps.iter().any(|step| step.edge == 2))
    }

    fn pollen(&self) -> &PollenField {
        self.router
            .fields()
            .pollen
            .as_ref()
            .expect("a pollen field")
    }
}

#[test]
fn the_wind_turns_a_fork_away_from_the_side_it_blows_pollen_onto() {
    let mut fork = Fork::new();
    fork.plan(noon(), &[Some(CALM), None, None]);
    assert!(fork.takes_upper());
    fork.plan(noon(), &[Some(NORTH); 3]);
    assert!(!fork.takes_upper());
    fork.plan(noon(), &[Some(SOUTH); 3]);
    assert!(fork.takes_upper());
    assert!(fork.pollen().attr_at(5, 0.0) > 0.0);
    assert_eq!(fork.pollen().attr_at(2, 0.0), 0.0);
}

#[test]
fn a_wind_that_turns_at_the_hour_flips_the_fork_only_once_the_walk_reaches_it() {
    let mut fork = Fork::new();
    let turning = [Some(SOUTH), Some(NORTH), Some(NORTH)];
    // Leaving a minute before the hour, every edge is walked in the next hour's wind.
    fork.plan(utc_at(2027, 5, 8, 12, 59), &turning);
    assert!(!fork.takes_upper());
    fork.plan(noon(), &turning);
    assert!(fork.takes_upper());
}

// Tiles a second plan reads from an emptied plane cache after a first plan at noon in a north
// wind: none when it reuses the first plan's near set.
fn tiles_for_a_second_plan(
    start_node: (usize, usize),
    departure_ms: f64,
    weights: Weights,
    refresh_pollen: bool,
) -> usize {
    let mut fork = Fork::new();
    fork.plan(noon(), &[Some(NORTH); 3]);
    if refresh_pollen {
        let edge_count = fork.router.graph().edge_count();
        fork.router.set_pollen(Some(pollen_inputs(edge_count)));
    }
    fork.router.wind_planes = PlaneCache::default();
    let start = snap_at(fork.router.graph(), start_node.0, start_node.1);
    let mut load = loader_of(in_a_band);
    let ends = (&start, &fork.dest);
    let reply = plan_on(
        &mut fork.router,
        ends,
        departure_ms,
        &weights,
        &[Some(NORTH); 3],
        &mut load,
    );
    reply.wind.expect("the wind applies").tiles_fetched
}

#[test]
fn the_same_walk_in_the_same_hour_reuses_its_near_set_and_a_change_asks_again() {
    let half_past = utc_at(2027, 5, 8, 12, 30);
    assert_eq!(
        tiles_for_a_second_plan((0, 0), half_past, pollen_weights(), false),
        0
    );
    assert!(tiles_for_a_second_plan((6, 0), noon(), pollen_weights(), false) > 0);
    let next_hour = utc_at(2027, 5, 8, 13, 0);
    assert!(tiles_for_a_second_plan((0, 0), next_hour, pollen_weights(), false) > 0);
    assert!(tiles_for_a_second_plan((0, 0), noon(), pollen_weights(), true) > 0);
}

#[test]
fn changed_weights_ask_again_instead_of_reusing_the_near_set() {
    let hilly = Weights {
        hill: 2.0,
        ..pollen_weights()
    };
    assert!(tiles_for_a_second_plan((0, 0), noon(), hilly, false) > 0);
}

#[test]
fn a_reused_plan_counts_the_hours_from_its_own_departure() {
    let mut fork = Fork::new();
    fork.plan(noon(), &[Some(NORTH); 3]);
    let later = utc_at(2027, 5, 8, 12, 40);
    fork.plan(later, &[Some(NORTH); 3]);
    let wind = fork.pollen().wind().expect("wind rows");
    assert_eq!(wind.depart_ms, later);
    let kept = fork.router.wind_keep.as_ref().expect("a kept plan");
    assert_eq!(kept.wind.depart_ms, later);
}

#[test]
fn a_tile_that_fails_to_load_leaves_the_plan_on_the_core() {
    let mut fork = Fork::new();
    let mut failing = |_: usize, _: i64, _: i64| -> Result<Option<Vec<u8>>, DecodeError> {
        Err(DecodeError::Invalid("decode failed".to_owned()))
    };
    let ends = (&fork.start, &fork.dest);
    let reply = plan_on(
        &mut fork.router,
        ends,
        noon(),
        &pollen_weights(),
        &[Some(NORTH); 3],
        &mut failing,
    );
    assert_eq!(reply.wind.expect("the wind applied").plans, 1);
    assert!(fork.router.wind_keep.is_none());
    assert!(fork.pollen().wind().is_none());
    assert!(fork.takes_upper());
}

#[test]
fn widening_recomputes_only_the_added_edges_and_lands_on_the_same_rows() {
    let graph = fork_graph();
    let mut levels = [0.0; SLOTS];
    levels[0] = 1.0;
    let field = PollenField {
        row: vec![0; graph.edge_count()],
        levels,
        layers: vec![0],
        wind: None,
    };
    let winds = [EAST, NORTH];
    let all = vec![1; graph.edge_count()];
    let first: Vec<u8> = (0..graph.edge_count())
        .map(|edge| u8::from(edge < 4))
        .collect();
    let added: Vec<u8> = first.iter().map(|&flag| 1 - flag).collect();
    let mut load = loader_of(in_a_band);
    let mut rows = |near: &[u8], planes: &mut PlaneCache, base: Option<&[Vec<u8>]>| {
        wind_rows(&graph, &field, near, &winds, &mut load, planes, base).expect("tiles load")
    };
    let whole = rows(&all, &mut PlaneCache::default(), None);
    let mut planes = PlaneCache::default();
    let part = rows(&first, &mut planes, None);
    let grown = rows(&added, &mut planes, Some(&part));
    assert_eq!(grown, whole);
    assert_ne!(part, whole);
}

// A straight 2 km street (edges 0-3) from node 0 to node 4, and through two tunnels a far street
// 2.6 km north (edge 5): the better way once the wind blows pollen over the near street. Its z14
// tile row lies north of any the near street reads.
const FAR_STREET: usize = 5;

fn detour_graph() -> Graph {
    graph_at(
        &[
            (100.0, 0.0),
            (100.0, 500.0),
            (100.0, 1000.0),
            (100.0, 1500.0),
            (100.0, 2000.0),
            (2700.0, 0.0),
            (2700.0, 2000.0),
        ],
        vec![
            walk(0, 1),
            walk(1, 2),
            walk(2, 3),
            walk(3, 4),
            tunnel(0, 5),
            walk(5, 6),
            tunnel(6, 4),
        ],
    )
}

// A detour plan with pollen everywhere the tiles load.
fn plan_detour(load: &mut TileLoader) -> (Router, PlanReply) {
    let graph = detour_graph();
    let (start, dest) = (snap_at(&graph, 0, 0), snap_at(&graph, 4, 3));
    let mut router = pollen_router(graph);
    let reply = plan_on(
        &mut router,
        (&start, &dest),
        noon(),
        &pollen_weights(),
        &[Some(EAST); 3],
        load,
    );
    (router, reply)
}

#[test]
fn a_card_outside_the_near_set_widens_it_once_and_never_plans_a_third_time() {
    let mut load = loader_of(|_, _| true);
    let (router, reply) = plan_detour(&mut load);
    assert_eq!(reply.wind.expect("the wind applied").plans, 2);
    let kept = router.wind_keep.as_ref().expect("a kept plan");
    assert!(kept.grown);
    assert_eq!(kept.near[FAR_STREET], 1);
}

#[test]
fn a_tile_failing_on_the_wider_look_keeps_the_first_near_set() {
    let mut everywhere = loader_of(|_, _| true);
    let mut load = |layer: usize, tile_x: i64, tile_y: i64| {
        if tile_y < ORIGIN_TILE - 1 {
            Err(DecodeError::Invalid("offline".to_owned()))
        } else {
            everywhere(layer, tile_x, tile_y)
        }
    };
    let (router, reply) = plan_detour(&mut load);
    assert_eq!(reply.wind.expect("the wind applied").plans, 1);
    let kept = router.wind_keep.as_ref().expect("a kept plan");
    assert!(!kept.grown);
    assert_eq!(kept.near[FAR_STREET], 0);
}

#[test]
fn a_stepwise_plan_waits_for_its_tiles_instead_of_planning_without_them() {
    let mut everywhere = loader_of(|_, _| true);
    let (_, whole) = plan_detour(&mut everywhere);
    let graph = detour_graph();
    let (start, dest) = (snap_at(&graph, 0, 0), snap_at(&graph, 4, 3));
    let mut router = pollen_router(graph);
    let fetched = RefCell::new(HashMap::new());
    let missing = RefCell::new(Vec::new());
    let mut load = |layer: usize, tile_x: i64, tile_y: i64| {
        let key = (layer, tile_x, tile_y);
        match fetched.borrow().get(&key) {
            Some(tile) => Ok(Option::clone(tile)),
            None => {
                missing.borrow_mut().push(key);
                Err(DecodeError::Invalid("still loading".to_owned()))
            }
        }
    };
    let winds = [Some(EAST); 3];
    let clock = clock_of(noon());
    let weights = pollen_weights();
    let request = WindRequest {
        winds: &winds,
        load: &mut load,
    };
    let mut preview = |_: &RouteResult| {};
    let mut future =
        pin!(router.plan_stepwise(&start, &dest, &clock, &weights, Some(request), &mut preview));
    let mut context = Context::from_waker(Waker::noop());
    let mut fetches = 0;
    let reply = loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(reply) => break reply,
            Poll::Pending => {
                let asked: Vec<_> = missing.borrow_mut().drain(..).collect();
                fetches += usize::from(!asked.is_empty());
                for (layer, tile_x, tile_y) in asked {
                    let tile = everywhere(layer, tile_x, tile_y).expect("a tile");
                    fetched.borrow_mut().insert((layer, tile_x, tile_y), tile);
                }
            }
        }
    };
    // The first near set's tiles, then the wider look's.
    assert_eq!(fetches, 2);
    assert_eq!(reply.plan, whole.plan);
    assert_eq!(reply.wind.expect("the wind applied").plans, 2);
}

#[test]
fn a_shade_bin_that_failed_to_load_is_tried_again_on_the_next_prepare() {
    let (lat, lng) = NEW_YORK;
    let (elevation, azimuth) = sun_position(july_midday(), lat, lng);
    let declination = declination_of(elevation, azimuth, lat);
    let bins = ShadeBins {
        edge_count: 4,
        bins: vec![ShadeBin {
            index: 0,
            season: season_band(declination) as f64,
            hour_angle: hour_angle_of(elevation, azimuth, lat, declination),
            elevation: 90.0,
            azimuth,
        }],
    };
    let fetched = Arc::new(AtomicBool::new(false));
    let loads = Arc::clone(&fetched);
    let shade = ShadeInputs {
        bins,
        load: Box::new(move |_| {
            if loads.load(Ordering::Relaxed) {
                Ok(shade_bin_file([255, 0, 0, 0], [0; 4]))
            } else {
                Err(DecodeError::Invalid("offline".to_owned()))
            }
        }),
    };
    let graph = graph_at(
        &[
            (0.0, 0.0),
            (0.0, 100.0),
            (0.0, 200.0),
            (0.0, 300.0),
            (0.0, 400.0),
        ],
        vec![walk(0, 1), walk(1, 2), walk(2, 3), walk(3, 4)],
    );
    let config = CityConfig {
        center: NEW_YORK,
        ..CityConfig::default()
    };
    let feeds = CityFeeds {
        shade: Some(shade),
        ..CityFeeds::default()
    };
    let mut router = Router::new(graph, config, feeds);
    let clock = clock_of(july_midday());
    let weights = Weights {
        shade: 1.0,
        ..sidewalk_weights()
    };
    assert!(router.prepare(&clock, &weights).shade.is_some());
    assert!(router.fields().shade.is_none());
    fetched.store(true, Ordering::Relaxed);
    let report = router.prepare(&clock, &weights);
    assert!(report.shade.is_none() && report.shade_rebuilt);
    assert!(router.fields().shade.is_some());
    assert!(!router.prepare(&clock, &weights).shade_rebuilt);
}

#[test]
fn a_failed_pollen_field_is_tried_again_on_the_next_prepare() {
    let graph = fork_graph();
    let mut inputs = pollen_inputs(graph.edge_count());
    inputs.index.edge_count += 1;
    let feeds = CityFeeds {
        pollen: Some(inputs),
        ..CityFeeds::default()
    };
    let mut router = Router::new(graph, CityConfig::default(), feeds);
    let clock = clock_of(noon());
    assert!(router.prepare(&clock, &pollen_weights()).pollen.is_some());
    assert!(router.prepare(&clock, &pollen_weights()).pollen.is_some());
    assert!(router.fields().pollen.is_none());
}
