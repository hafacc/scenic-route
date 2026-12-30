use std::sync::atomic::AtomicUsize;

use scenic_core::test_graph::{self, EdgeSpec, GraphSpec, NodeSpec};
use scenic_core::{haversine_meters, project_x, project_y};

use super::*;
use crate::store::tests::{BASE, Fixture, START, regions};

const DAY: i64 = 24 * 60 * 60 * 1000;
const NYC: Option<&str> = Some("nyc");
const ORIGIN: (f64, f64) = (-73.98, 40.75);
// One street running east from the origin, about 170 m, then a second on from its end.
const STREET_UNITS: i32 = 2000;

pub(crate) fn street_graph() -> Vec<u8> {
    let length = |from: i32, to: i32| {
        haversine_meters(
            ORIGIN.1,
            ORIGIN.0 + f64::from(from) * 1e-6,
            ORIGIN.1,
            ORIGIN.0 + f64::from(to) * 1e-6,
        ) as f32
    };
    // The snap index reads an edge's stored geometry, as every real graph has.
    let street = |a: u32, b: u32, source_id: u32| EdgeSpec {
        source_id,
        geometry: Some(vec![
            (a as i32 * STREET_UNITS, 0),
            (b as i32 * STREET_UNITS, 0),
        ]),
        ..EdgeSpec::walk(
            a,
            b,
            length(a as i32 * STREET_UNITS, b as i32 * STREET_UNITS),
        )
    };
    test_graph::encode(&GraphSpec {
        origin_lng: ORIGIN.0,
        origin_lat: ORIGIN.1,
        nodes: (0..3)
            .map(|node| NodeSpec {
                qx: node * STREET_UNITS,
                ..NodeSpec::default()
            })
            .collect(),
        edges: vec![street(0, 1, 7000), street(1, 2, 7001)],
        ..GraphSpec::default()
    })
}

// A walk along the first street, a fix every 10 s and 14 m, from `start`.
pub(crate) fn stroll(start: i64) -> Vec<WalkFix> {
    (0..12)
        .map(|step| WalkFix {
            lat: ORIGIN.1,
            lng: ORIGIN.0 + f64::from(step) * 0.000_166,
            accuracy: 5.0,
            speed: Some(1.4),
            at_ms: start + i64::from(step) * 10_000,
        })
        .collect()
}

struct Opened {
    walks: Arc<Walks>,
    path: PathBuf,
    fixture: Fixture,
    overlays: Arc<Overlays>,
}

fn open(name: &str) -> Opened {
    let fixture = Fixture::new(&format!("walks-{name}"), &[("routing/nyc.bin", "g1")], &[]);
    fixture
        .fake
        .serve_data("g1", "routing/nyc.bin", &street_graph());
    let overlays = Arc::new(Overlays::over_store(
        Arc::clone(&fixture.store),
        regions(),
        Vec::new(),
    ));
    let path = std::env::temp_dir()
        .join(format!("scenic-walks-{name}-{}", std::process::id()))
        .join("walks.sqlite");
    let _ = fs::remove_dir_all(path.parent().expect("a folder"));
    let walks = Walks::open(path.display().to_string(), regions()).expect("walks");
    Opened {
        walks,
        path,
        fixture,
        overlays,
    }
}

impl Opened {
    fn settle(&self, shown: Option<&str>, now_ms: i64) -> WalkSettle {
        self.walks.settle(
            Arc::clone(&self.fixture.store),
            Arc::clone(&self.overlays),
            shown.map(str::to_owned),
            now_ms,
        )
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.path.parent().expect("a folder"));
    }
}

#[derive(Default)]
struct Heard(AtomicUsize);

impl WalksListener for Heard {
    fn changed(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

// Whether any file beside the walks file holds the strolls' latitude, as SQLite stores a real
// (big-endian) or in either byte order.
fn holds_a_fix(opened: &Opened) -> bool {
    let folder = opened.path.parent().expect("a folder");
    let patterns = [ORIGIN.1.to_be_bytes(), ORIGIN.1.to_le_bytes()];
    fs::read_dir(folder).expect("the folder").any(|entry| {
        let bytes = fs::read(entry.expect("an entry").path()).expect("a file");
        bytes
            .windows(8)
            .any(|window| patterns.iter().any(|pattern| window == pattern))
    })
}

// A second connection to the walks file, as another writer would be.
fn beside(opened: &Opened) -> Connection {
    Connection::open(&opened.path).expect("a second connection")
}

#[test]
fn queued_fixes_survive_a_reopen_and_wait_for_their_streets() {
    let opened = open("reopen");
    // By the system clock, which opening prunes by.
    let now = now_ms() as i64;
    opened.walks.log(stroll(now - 200_000));
    let reopened = Walks::open(opened.path.display().to_string(), regions()).expect("walks again");
    let settled = reopened.settle(
        Arc::clone(&opened.fixture.store),
        Arc::clone(&opened.overlays),
        None,
        now,
    );
    assert_eq!(
        settled,
        WalkSettle {
            counted: 0,
            waiting: 12
        }
    );
    assert_eq!(reopened.count(), 0);
}

#[test]
fn a_walk_counts_its_street_once_its_graph_is_fetched() {
    let opened = open("fetch");
    let heard = Arc::new(Heard::default());
    opened
        .walks
        .subscribe(Arc::clone(&heard) as Arc<dyn WalksListener>);
    let before = opened.walks.version();
    opened.walks.log(stroll(START));
    // In the background, with the graph not on the phone, nothing is fetched.
    let requests = opened.fixture.fake.count();
    assert_eq!(opened.settle(None, START + 200_000).waiting, 12);
    assert_eq!(opened.fixture.fake.count(), requests);
    assert_eq!(heard.0.load(Ordering::SeqCst), 0);

    let settled = opened.settle(NYC, START + 200_000);
    assert_eq!(
        settled,
        WalkSettle {
            counted: 1,
            waiting: 0
        }
    );
    assert_eq!(opened.walks.count(), 1);
    assert!(opened.walks.here("nyc".to_owned(), START + 200_000));
    assert!(!opened.walks.here("stl".to_owned(), START + 200_000));
    assert!(opened.walks.version() > before);
    assert_eq!(heard.0.load(Ordering::SeqCst), 1);
    let records = opened.walks.records("nyc");
    let record = records.values().next().expect("a street");
    assert_eq!(record.weight, 1.0);
}

#[test]
fn a_graph_on_the_phone_is_matched_in_the_background_and_the_walk_carries_on() {
    let opened = open("background");
    opened
        .fixture
        .store
        .file("routing/nyc.bin".to_owned(), None)
        .expect("fetched");
    let fixes = stroll(START);
    // Half the walk, settled; then the rest, settled again, still one pass of one street.
    opened.walks.log(fixes[..4].to_vec());
    assert_eq!(opened.settle(None, START + 40_000).counted, 0);
    opened.walks.log(fixes[4..].to_vec());
    let settled = opened.settle(None, START + 200_000);
    assert_eq!(settled.counted, 1);
    assert_eq!(settled.waiting, 0);
    assert_eq!(opened.walks.count(), 1);
}

#[test]
fn fixes_outside_every_region_or_handed_in_twice_are_dropped() {
    let opened = open("dropped");
    let fixes = stroll(START);
    let mut far = fixes[0];
    far.lat = 0.0;
    opened.walks.log(vec![far, fixes[0], fixes[1]]);
    opened.walks.log(vec![fixes[1], fixes[0], fixes[2]]);
    assert_eq!(opened.settle(None, START + 60_000).waiting, 3);
}

#[test]
fn a_fix_waits_seven_days_for_its_streets() {
    let opened = open("week");
    opened.walks.log(stroll(START));
    assert_eq!(opened.settle(None, START + 6 * DAY).waiting, 12);
    assert_eq!(opened.settle(None, START + 8 * DAY).waiting, 0);
    // A newer fix also clears the queue of week-old ones as it is logged.
    opened.walks.log(stroll(START + 8 * DAY));
    opened.walks.log(stroll(START + 16 * DAY));
    assert_eq!(opened.settle(None, START + 16 * DAY).waiting, 12);
}

#[test]
fn a_street_not_walked_again_in_six_months_is_let_go() {
    let opened = open("months");
    opened.walks.log(stroll(START));
    assert_eq!(opened.settle(NYC, START + 200_000).counted, 1);
    assert_eq!(opened.settle(NYC, START + 182 * DAY).waiting, 0);
    assert_eq!(opened.walks.count(), 1);
    let version = opened.walks.version();
    opened.settle(NYC, START + 184 * DAY);
    assert_eq!(opened.walks.count(), 0);
    assert!(opened.walks.version() > version);
}

#[test]
fn forgetting_empties_the_file() {
    let opened = open("forget");
    opened.walks.log(stroll(START));
    opened.settle(NYC, START + 200_000);
    // A second walk, still queued.
    opened.walks.log(stroll(START + DAY));
    assert_eq!(opened.walks.count(), 1);
    opened.walks.forget().expect("forgotten");
    assert_eq!(opened.walks.count(), 0);
    assert_eq!(
        opened.settle(NYC, START + DAY + 200_000),
        WalkSettle::default()
    );
    // No fix's coordinates are left anywhere in the file or its journal.
    assert!(!holds_a_fix(&opened));
    // The next walk counts afresh.
    opened.walks.log(stroll(START + 2 * DAY));
    assert_eq!(opened.settle(NYC, START + 2 * DAY + 200_000).counted, 1);
}

#[test]
fn the_history_layer_draws_the_streets_walked() {
    let opened = open("layer");
    let tile = |z: u32| {
        opened
            .overlays
            .tile(
                "walks-heat".to_owned(),
                z,
                (project_x(ORIGIN.0, z) / 256.0) as u32,
                (project_y(ORIGIN.1, z) / 256.0) as u32,
                false,
                1,
            )
            .expect("a tile")
    };
    assert_eq!(tile(12), None);
    opened.overlays.set_walks(Some(Arc::clone(&opened.walks)));
    assert_eq!(tile(12), None);
    opened.walks.log(stroll(START));
    opened.settle(NYC, START + 200_000);
    for z in [12, 16] {
        assert_eq!(&tile(z).expect("heat")[1..4], b"PNG");
    }
    opened.overlays.set_walks(None);
    assert_eq!(tile(12), None);
}

#[test]
fn no_matched_fix_is_left_in_the_files() {
    let opened = open("matched");
    opened.walks.log(stroll(START));
    assert!(holds_a_fix(&opened));
    assert_eq!(opened.settle(NYC, START + 200_000).counted, 1);
    assert!(!holds_a_fix(&opened));
}

#[test]
fn only_the_region_on_screen_is_fetched() {
    let opened = open("shown");
    opened.walks.log(stroll(START));
    let requests = opened.fixture.fake.count();
    assert_eq!(opened.settle(Some("stl"), START + 200_000).waiting, 12);
    assert_eq!(opened.fixture.fake.count(), requests);
    assert_eq!(opened.settle(NYC, START + 200_000).counted, 1);
}

#[test]
fn opening_deletes_week_old_fixes_and_six_month_old_streets() {
    let opened = open("open-prune");
    let now = now_ms() as i64;
    let beside = beside(&opened);
    for at in [now - 8 * DAY, now - DAY] {
        beside
            .execute(
                "INSERT INTO fixes (region, at, lat, lng, accuracy) VALUES ('nyc', ?1, 40.75, -73.98, 5)",
                [at],
            )
            .expect("a fix");
    }
    for (key, at) in [(1, now - 200 * DAY), (2, now - DAY)] {
        beside
            .execute(
                "INSERT INTO streets (region, key, weight, at) VALUES ('nyc', ?1, 1, ?2)",
                [key, at],
            )
            .expect("a street");
    }
    drop(beside);
    let reopened = Walks::open(opened.path.display().to_string(), regions()).expect("walks again");
    assert_eq!(reopened.waiting(), 1);
    assert_eq!(reopened.count(), 1);
}

#[test]
fn pruning_deletes_by_age_with_no_settle() {
    let opened = open("prune");
    let heard = Arc::new(Heard::default());
    opened
        .walks
        .subscribe(Arc::clone(&heard) as Arc<dyn WalksListener>);
    opened.walks.log(stroll(START));
    opened.settle(NYC, START + 200_000);
    opened.walks.log(stroll(START + DAY));
    assert_eq!((opened.walks.count(), opened.walks.waiting()), (1, 12));
    let heard_before = heard.0.load(Ordering::SeqCst);

    opened.walks.prune(START + 7 * DAY);
    assert_eq!(opened.walks.waiting(), 12);
    opened.walks.prune(START + 9 * DAY);
    assert_eq!((opened.walks.count(), opened.walks.waiting()), (1, 0));
    assert_eq!(heard.0.load(Ordering::SeqCst), heard_before);

    let version = opened.walks.version();
    opened.walks.prune(START + 184 * DAY);
    assert_eq!(opened.walks.count(), 0);
    assert!(opened.walks.version() > version);
    assert_eq!(heard.0.load(Ordering::SeqCst), heard_before + 1);
}

#[test]
fn clearing_the_queue_keeps_the_streets() {
    let opened = open("clear");
    opened.walks.log(stroll(START));
    opened.settle(NYC, START + 200_000);
    opened.walks.log(stroll(START + DAY));
    assert_eq!(opened.walks.waiting(), 12);
    opened.walks.clear_queue().expect("cleared");
    assert_eq!((opened.walks.count(), opened.walks.waiting()), (1, 0));
    assert!(!holds_a_fix(&opened));
}

#[test]
fn a_file_that_will_not_open_is_made_anew() {
    let opened = open("corrupt");
    opened.walks.log(stroll(START));
    let garbage = b"not a database, just bytes ".repeat(300);
    fs::write(&opened.path, &garbage).expect("garbage");
    let mut wal = opened.path.clone().into_os_string();
    wal.push("-wal");
    fs::write(&wal, &garbage).expect("a garbage log");
    let reopened = Walks::open(opened.path.display().to_string(), regions()).expect("made anew");
    assert!(!fs::exists(&wal).expect("a folder"));
    assert_eq!((reopened.count(), reopened.waiting()), (0, 0));
    reopened.log(stroll(START));
    let settled = reopened.settle(
        Arc::clone(&opened.fixture.store),
        Arc::clone(&opened.overlays),
        NYC.map(str::to_owned),
        START + 200_000,
    );
    assert_eq!(settled.counted, 1);
    assert_eq!(reopened.count(), 1);
}

#[test]
fn a_failed_write_leaves_its_fixes_to_count_next_time() {
    let opened = open("failed");
    opened.walks.log(stroll(START));
    beside(&opened)
        .execute_batch(
            "CREATE TRIGGER full BEFORE INSERT ON streets BEGIN SELECT RAISE(ABORT, 'full'); END;",
        )
        .expect("a failing write");
    opened.settle(NYC, START + 200_000);
    assert_eq!((opened.walks.count(), opened.walks.waiting()), (0, 12));
    beside(&opened)
        .execute_batch("DROP TRIGGER full;")
        .expect("writes again");
    // The matcher that saw the fixes the first time was not kept, so the street counts now.
    assert_eq!(opened.settle(NYC, START + 200_000).counted, 1);
    assert_eq!((opened.walks.count(), opened.walks.waiting()), (1, 0));
}

#[test]
fn a_forget_during_a_settle_writes_nothing_and_ends_the_walk() {
    let opened = open("forget-settle");
    opened.walks.log(stroll(START));
    let walks = Arc::clone(&opened.walks);
    // The settle has read the queue and is fetching the graph when the forget comes.
    opened.fixture.fake.during.lock().unwrap().insert(
        format!("{BASE}d/g1/routing/nyc.bin"),
        Box::new(move || walks.forget().expect("forgotten")),
    );
    assert_eq!(opened.settle(NYC, START + 200_000), WalkSettle::default());
    assert_eq!((opened.walks.count(), opened.walks.waiting()), (0, 0));
    assert!(!holds_a_fix(&opened));
    // The half-matched walk was dropped with the rest: the same stroll counts afresh.
    opened.walks.log(stroll(START + 400_000));
    assert_eq!(opened.settle(NYC, START + 600_000).counted, 1);
}
