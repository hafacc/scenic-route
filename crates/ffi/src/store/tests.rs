//! The store over a fake network and a temporary folder.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64};
use std::thread;
use std::time::Duration;

use super::*;
use crate::overlays::RegionBounds;

pub(crate) const BASE: &str = "https://data.test/";
const KB: usize = 1024;
const MINUTE: i64 = 60 * 1000;
pub(crate) const HOUR: i64 = 60 * MINUTE;
// 2026-12-02 noon UTC, the winter band.
pub(crate) const START: i64 = 1_796_212_800_000;

/// Set when the store stops a download.
#[derive(Default)]
struct Stopped(AtomicBool);

impl CancelListener for Stopped {
    fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Work a request runs once before it is answered.
pub(crate) type Hook = Box<dyn FnOnce() + Send>;

/// A network of canned answers that counts every request.
#[derive(Default)]
pub(crate) struct Fake {
    replies: Mutex<HashMap<String, (u16, Vec<u8>)>>,
    calls: Mutex<Vec<(String, u32)>>,
    pub(crate) offline: AtomicBool,
    delay_ms: AtomicU64,
    pub(crate) during: Mutex<HashMap<String, Hook>>,
}

impl Fake {
    pub(crate) fn serve(&self, url: &str, status: u16, body: &[u8]) {
        self.replies
            .lock()
            .unwrap()
            .insert(url.to_owned(), (status, body.to_vec()));
    }

    pub(crate) fn serve_data(&self, hash: &str, path: &str, body: &[u8]) {
        self.serve(&format!("{BASE}d/{hash}/{path}"), 200, body);
    }

    fn answer(&self, url: &str, timeout_ms: u32) -> Result<(u16, Vec<u8>), ScenicError> {
        self.answer_unless(url, timeout_ms, None)
    }

    /// Answers after the delay, or fails with `Cancelled` once `stopped` is set during it.
    fn answer_unless(
        &self,
        url: &str,
        timeout_ms: u32,
        stopped: Option<&Stopped>,
    ) -> Result<(u16, Vec<u8>), ScenicError> {
        self.calls
            .lock()
            .unwrap()
            .push((url.to_owned(), timeout_ms));
        let is_stopped = || stopped.is_some_and(|stopped| stopped.0.load(Ordering::SeqCst));
        for _ in 0..self.delay_ms.load(Ordering::Relaxed).div_ceil(10) {
            if is_stopped() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        if is_stopped() {
            return Err(ScenicError::Cancelled);
        }
        let hook = self.during.lock().unwrap().remove(url);
        if let Some(hook) = hook {
            hook();
        }
        if self.offline.load(Ordering::Relaxed) {
            return Err(ScenicError::Fetch {
                path: url.to_owned(),
                reason: "offline".to_owned(),
            });
        }
        Ok(self
            .replies
            .lock()
            .unwrap()
            .get(url)
            .cloned()
            .unwrap_or((404, Vec::new())))
    }

    pub(crate) fn count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    pub(crate) fn count_of(&self, url: &str) -> usize {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(called, _)| called == url)
            .count()
    }

    fn timeouts_of(&self, url: &str) -> Vec<u32> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(called, _)| called == url)
            .map(|(_, timeout)| *timeout)
            .collect()
    }
}

impl Transport for Fake {
    fn get(&self, url: String, timeout_ms: u32) -> Result<HttpReply, ScenicError> {
        let (status, body) = self.answer(&url, timeout_ms)?;
        Ok(HttpReply { status, body })
    }

    fn download(
        &self,
        url: String,
        to: String,
        _progress: Option<Arc<dyn ProgressListener>>,
        cancel: Arc<DownloadCancel>,
    ) -> Result<u16, ScenicError> {
        let stopped = Arc::new(Stopped::default());
        cancel.on_cancel(Arc::clone(&stopped) as Arc<dyn CancelListener>);
        let (status, body) = self.answer_unless(&url, 0, Some(&stopped))?;
        if status == 200 {
            fs::write(to, body).expect("a temporary file");
        }
        Ok(status)
    }

    fn size(&self, url: String) -> Option<u64> {
        let (status, body) = self.answer(&url, 0).ok()?;
        (status == 200).then_some(body.len() as u64)
    }
}

fn unit_map(units: &[(&str, &str)]) -> Vec<u8> {
    let units: serde_json::Map<String, serde_json::Value> = units
        .iter()
        .map(|(unit, hash)| ((*unit).to_owned(), json!(hash)))
        .collect();
    json!({"base": BASE, "units": units})
        .to_string()
        .into_bytes()
}

pub(crate) fn feed_pointer(feeds: &[(&str, &str)]) -> Vec<u8> {
    let feeds: serde_json::Map<String, serde_json::Value> = feeds
        .iter()
        .map(|(unit, hash)| ((*unit).to_owned(), json!(hash)))
        .collect();
    json!({"feeds": feeds, "previous": {}, "files": {}})
        .to_string()
        .into_bytes()
}

fn unit_map_url() -> String {
    data_index_urls().remove(0)
}

pub(crate) fn feeds_url() -> String {
    format!("{BASE}{FEED_POINTER}")
}

fn region(id: &str, bounds: RegionBounds, overlays: &[&str]) -> RegionInfo {
    RegionInfo {
        id: id.to_owned(),
        bounds,
        overlays: overlays.iter().map(|layer| (*layer).to_owned()).collect(),
        time_zone: String::new(),
        evergreen: false,
        center: None,
        max_ferry_wait_seconds: None,
        max_transit_wait_seconds: None,
    }
}

pub(crate) fn regions() -> Vec<RegionInfo> {
    vec![
        region(
            "nyc",
            RegionBounds {
                south: 40.4968,
                west: -74.2555,
                north: 40.9155,
                east: -73.6995,
            },
            &["landmarks", "shade", "scaffolding"],
        ),
        region(
            "stl",
            RegionBounds {
                south: 38.531,
                west: -90.4547,
                north: 38.777,
                east: -90.0391,
            },
            &["landmarks"],
        ),
    ]
}

/// A store in its own empty folder, its caps divided by 1024: the viewed cap 1 MiB, the kept
/// 128 KiB.
pub(crate) struct Fixture {
    pub(crate) store: Arc<Store>,
    pub(crate) fake: Arc<Fake>,
    clock: Arc<AtomicI64>,
    root: PathBuf,
}

impl Fixture {
    pub(crate) fn new(name: &str, units: &[(&str, &str)], feeds: &[(&str, &str)]) -> Self {
        let root = std::env::temp_dir().join(format!("scenic-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let fake = Arc::new(Fake::default());
        fake.serve(&unit_map_url(), 200, &unit_map(units));
        fake.serve(&feeds_url(), 200, &feed_pointer(feeds));
        let clock = Arc::new(AtomicI64::new(START));
        let read_clock = Arc::clone(&clock);
        let store = Store::open_with(
            &root,
            Arc::clone(&fake) as Arc<dyn Transport>,
            regions(),
            Box::new(move || read_clock.load(Ordering::Relaxed)),
            Limits { scale: 1024 },
        )
        .expect("a store");
        store.refresh(START);
        Self {
            store,
            fake,
            clock,
            root,
        }
    }

    fn now(&self) -> i64 {
        self.clock.load(Ordering::Relaxed)
    }

    pub(crate) fn advance(&self, by: i64) -> i64 {
        self.clock.fetch_add(by, Ordering::Relaxed) + by
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.store.read(path.to_owned()).expect("a read")
    }

    fn has(&self, path: &str) -> bool {
        self.store.has(path.to_owned())
    }

    pub(crate) fn on_disk(&self, key: &str) -> bool {
        self.root.join(key).is_file()
    }

    /// Bytes of every file under `d/` and `basemap/`.
    fn disk_bytes(&self) -> u64 {
        fn walk(folder: &Path) -> u64 {
            fs::read_dir(folder).map_or(0, |entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|entry| {
                        let path = entry.path();
                        if path.is_dir() {
                            walk(&path)
                        } else {
                            fs::metadata(&path).map_or(0, |metadata| metadata.len())
                        }
                    })
                    .sum()
            })
        }
        walk(&self.root.join("d")) + walk(&self.root.join("basemap"))
    }

    /// Publishes a new unit map and refreshes an hour later.
    pub(crate) fn deploy(&self, units: &[(&str, &str)]) -> StoreStatus {
        self.fake.serve(&unit_map_url(), 200, &unit_map(units));
        let now = self.advance(HOUR);
        self.store.refresh(now)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn a_read_fetches_once_then_reads_the_disk_and_two_readers_share_one_fetch() {
    let fixture = Fixture::new(
        "once",
        &[("trees/nyc.bin", "t1"), ("art/nyc.bin", "a1")],
        &[],
    );
    fixture.fake.serve_data("t1", "trees/nyc.bin", b"trees");
    assert_eq!(
        fixture.read("trees/nyc.bin").as_deref(),
        Some(&b"trees"[..])
    );
    let before = fixture.fake.count();
    assert_eq!(
        fixture.read("trees/nyc.bin").as_deref(),
        Some(&b"trees"[..])
    );
    assert_eq!(fixture.fake.count(), before);

    fixture.fake.serve_data("a1", "art/nyc.bin", b"art");
    fixture.fake.delay_ms.store(100, Ordering::Relaxed);
    let readers: Vec<_> = (0..2)
        .map(|_| {
            let store = Arc::clone(&fixture.store);
            thread::spawn(move || store.read("art/nyc.bin".to_owned()).expect("a read"))
        })
        .collect();
    for reader in readers {
        assert_eq!(
            reader.join().expect("a reader").as_deref(),
            Some(&b"art"[..])
        );
    }
    assert_eq!(fixture.fake.count_of(&format!("{BASE}d/a1/art/nyc.bin")), 1);
}

#[test]
fn a_404_is_remembered_under_its_hash_and_asked_again_under_a_new_one() {
    let fixture = Fixture::new("gone", &[("trees/nyc.bin", "t1")], &[]);
    let old = format!("{BASE}d/t1/trees/nyc.bin");
    assert_eq!(fixture.read("trees/nyc.bin"), None);
    assert_eq!(fixture.read("trees/nyc.bin"), None);
    assert_eq!(fixture.fake.count_of(&old), 1);
    assert_eq!(fixture.read("absent/nyc.bin"), None);
    assert!(
        !fixture
            .fake
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|(url, _)| url.contains("absent"))
    );

    fixture.deploy(&[("trees/nyc.bin", "t2")]);
    fixture.fake.serve_data("t2", "trees/nyc.bin", b"new trees");
    assert_eq!(
        fixture.read("trees/nyc.bin").as_deref(),
        Some(&b"new trees"[..])
    );
}

#[test]
fn a_feed_is_found_through_its_pointer_retried_once_and_served_from_an_older_copy() {
    let fixture = Fixture::new(
        "feeds",
        &[],
        &[("pollen/nyc.json", "p1"), ("sheds/nyc", "s1")],
    );
    fixture
        .fake
        .serve_data("s1", "sheds/nyc/sheds.tsv", b"sheds one");
    assert_eq!(
        fixture.read("sheds/nyc/sheds.tsv").as_deref(),
        Some(&b"sheds one"[..])
    );

    // The daily job moved the pollen dates on after the pointer was read.
    fixture.fake.serve(
        &feeds_url(),
        200,
        &feed_pointer(&[("pollen/nyc.json", "p2"), ("sheds/nyc", "s1")]),
    );
    fixture
        .fake
        .serve_data("p2", "pollen/nyc.json", b"pollen two");
    let pointer_reads = fixture.fake.count_of(&feeds_url());
    assert_eq!(
        fixture.read("pollen/nyc.json").as_deref(),
        Some(&b"pollen two"[..])
    );
    assert_eq!(fixture.fake.count_of(&feeds_url()), pointer_reads + 1);

    // A downloaded region keeps its sheds while the new copy cannot be fetched.
    fixture.store.pin_region("nyc".to_owned(), true);
    fixture.fake.serve(
        &feeds_url(),
        200,
        &feed_pointer(&[("pollen/nyc.json", "p2"), ("sheds/nyc", "s2")]),
    );
    fixture
        .fake
        .serve(&format!("{BASE}d/s2/sheds/nyc/sheds.tsv"), 500, b"");
    fixture.store.refresh(fixture.advance(HOUR));
    assert!(fixture.on_disk("d/s1/sheds/nyc/sheds.tsv"));
    assert_eq!(
        fixture.read("sheds/nyc/sheds.tsv").as_deref(),
        Some(&b"sheds one"[..])
    );
    fixture.fake.offline.store(true, Ordering::Relaxed);
    assert_eq!(
        fixture.read("sheds/nyc/sheds.tsv").as_deref(),
        Some(&b"sheds one"[..])
    );
}

// Web cases 5, 45, 46 and 48: the pointers go to the network first, a stored copy answers when
// the network errs, fails or stalls, and a copy shortens the wait to three seconds.
#[test]
fn the_pointers_go_to_the_network_first_and_fall_back_to_the_copy() {
    let fixture = Fixture::new("pointers", &[("trees/nyc.bin", "t1")], &[]);
    assert_eq!(
        fixture.fake.timeouts_of(&unit_map_url()),
        vec![FULL_WAIT_MS]
    );
    assert_eq!(fixture.fake.timeouts_of(&feeds_url()), vec![FULL_WAIT_MS]);

    let before = fixture.fake.count();
    let status = fixture.store.refresh(fixture.advance(30 * MINUTE));
    assert_eq!(fixture.fake.count(), before);
    assert!(!status.offline);

    fixture.fake.serve(&unit_map_url(), 500, b"");
    fixture.fake.serve(&feeds_url(), 500, b"");
    let status = fixture.store.refresh(fixture.advance(HOUR));
    assert!(status.offline);
    assert_eq!(
        fixture.fake.timeouts_of(&unit_map_url()),
        vec![FULL_WAIT_MS, NETWORK_WAIT_MS]
    );
    assert_eq!(
        fixture.fake.timeouts_of(&feeds_url()),
        vec![FULL_WAIT_MS, NETWORK_WAIT_MS]
    );
    fixture.fake.serve_data("t1", "trees/nyc.bin", b"trees");
    assert_eq!(
        fixture.read("trees/nyc.bin").as_deref(),
        Some(&b"trees"[..])
    );

    fixture.fake.offline.store(true, Ordering::Relaxed);
    let status = fixture.store.refresh(fixture.advance(HOUR));
    assert!(status.offline);
    assert!(fixture.has("trees/nyc.bin"));

    // A published newer generation asks the app for an update.
    fixture.fake.offline.store(false, Ordering::Relaxed);
    fixture
        .fake
        .serve(&unit_map_url(), 200, &unit_map(&[("trees/nyc.bin", "t1")]));
    fixture.fake.serve(
        &format!("{DATA_HOST}live/data-{}.json", DATA_GENERATION + 1),
        200,
        b"{}",
    );
    assert!(
        fixture
            .store
            .refresh(fixture.advance(HOUR))
            .newer_generation
    );
}

#[test]
fn eviction_drops_the_oldest_but_never_a_graph_or_a_pinned_path() {
    let tiles: Vec<String> = (0..5)
        .map(|x| format!("tiles/canopy/14/{x}/1.webp"))
        .collect();
    let fixture = Fixture::new(
        "evict",
        &[
            ("tiles/canopy/14", "c1"),
            ("routing/nyc.bin", "g1"),
            ("landmarks/nyc.bin", "l1"),
        ],
        &[],
    );
    let tile = vec![7; 300 * KB];
    for path in &tiles {
        fixture.fake.serve_data("c1", path, &tile);
    }
    fixture
        .fake
        .serve_data("g1", "routing/nyc.bin", &vec![1; 200 * KB]);
    fixture
        .fake
        .serve_data("l1", "landmarks/nyc.bin", &vec![2; 300 * KB]);

    // The graph is over the kept cap on its own, and stays.
    assert!(fixture.read("routing/nyc.bin").is_some());
    assert!(fixture.has("routing/nyc.bin"));
    fixture.store.pin_region("nyc".to_owned(), false);
    assert!(fixture.read("landmarks/nyc.bin").is_some());

    for path in &tiles[..3] {
        fixture.advance(MINUTE);
        assert!(fixture.read(path).is_some());
    }
    // Inside ten minutes of its storing a read leaves the first tile the oldest.
    fixture.clock.store(START + 5 * MINUTE, Ordering::Relaxed);
    fixture.read(&tiles[0]);
    fixture.advance(MINUTE);
    fixture.read(&tiles[3]);
    assert!(!fixture.has(&tiles[0]));
    assert!(fixture.has(&tiles[1]));

    // Past ten minutes a read moves the second tile to the front of the line.
    fixture.clock.store(START + 20 * MINUTE, Ordering::Relaxed);
    fixture.read(&tiles[1]);
    fixture.advance(MINUTE);
    fixture.read(&tiles[4]);
    assert!(fixture.has(&tiles[1]));
    assert!(!fixture.has(&tiles[2]));
    assert!(fixture.has("landmarks/nyc.bin"));
    assert!(fixture.has("routing/nyc.bin"));

    fixture
        .store
        .set_coverage("recent".to_owned())
        .expect("a coverage");
    assert_eq!(fixture.store.coverage(), "recent");
    assert!(fixture.store.usage().viewed_bytes <= 250 * KB as u64);
    assert!(fixture.has("landmarks/nyc.bin"));
    assert!(fixture.store.set_coverage("everything".to_owned()).is_err());
}

#[test]
fn a_bin_of_another_season_deletes_the_region_s_old_season_in_both_classes() {
    let fixture = Fixture::new(
        "season",
        &[
            ("routing/shade", "rb"),
            ("routing/shade/nyc/1.bin", "r1"),
            ("routing/shade/nyc/2.bin", "r2"),
            ("routing/shade/stl/1.bin", "x1"),
            ("tiles/shade/nyc", "tb"),
            ("tiles/shade/nyc/1", "t1"),
        ],
        &[],
    );
    let table = br#"[{"index":1,"season":0},{"index":2,"season":3}]"#;
    fixture
        .fake
        .serve_data("rb", "routing/shade/nyc/bins.json", table);
    fixture
        .fake
        .serve_data("rb", "routing/shade/stl/bins.json", table);
    fixture
        .fake
        .serve_data("tb", "tiles/shade/nyc/buckets.json", table);
    for (hash, path) in [
        ("r1", "routing/shade/nyc/1.bin"),
        ("r2", "routing/shade/nyc/2.bin"),
        ("x1", "routing/shade/stl/1.bin"),
        ("t1", "tiles/shade/nyc/1/16/1/1.webp"),
    ] {
        fixture.fake.serve_data(hash, path, b"bin");
    }
    for path in [
        "routing/shade/nyc/1.bin",
        "tiles/shade/nyc/1/16/1/1.webp",
        "routing/shade/stl/1.bin",
    ] {
        assert!(fixture.read(path).is_some(), "{path}");
    }
    assert!(fixture.has("tiles/shade/nyc/1/16/1/1.webp"));
    assert!(fixture.read("routing/shade/nyc/2.bin").is_some());
    assert!(!fixture.has("routing/shade/nyc/1.bin"));
    assert!(!fixture.has("tiles/shade/nyc/1/16/1/1.webp"));
    assert!(fixture.has("routing/shade/nyc/2.bin"));
    assert!(fixture.has("routing/shade/stl/1.bin"));
    assert!(fixture.has("routing/shade/nyc/bins.json"));
}

// Web cases 27 to 29.
#[test]
fn a_new_unit_map_sweeps_what_changed_or_went_and_keeps_the_rest() {
    let fixture = Fixture::new(
        "sweep",
        &[
            ("routing/nyc.bin", "g1"),
            ("trees/nyc.bin", "t1"),
            ("landmarks/nyc.bin", "l1"),
        ],
        &[("sheds/nyc", "s1")],
    );
    for (hash, path) in [
        ("g1", "routing/nyc.bin"),
        ("t1", "trees/nyc.bin"),
        ("l1", "landmarks/nyc.bin"),
        ("s1", "sheds/nyc/sheds.tsv"),
    ] {
        fixture.fake.serve_data(hash, path, b"data");
        assert!(fixture.read(path).is_some(), "{path}");
    }
    let tile = "https://api.protomaps.com/tiles/v4/15/9649/12315.mvt?key=abc";
    fixture.fake.serve(tile, 200, b"tile");
    fixture.store.basemap_tile(tile.to_owned()).expect("a tile");

    let status = fixture.deploy(&[("routing/nyc.bin", "g2"), ("landmarks/nyc.bin", "l1")]);
    assert_eq!((status.swept_files, status.swept_bytes), (2, 8));
    assert!(!fixture.on_disk("d/g1/routing/nyc.bin"));
    assert!(!fixture.on_disk("d/t1/trees/nyc.bin"));
    assert!(!fixture.root.join("d/g1").exists());
    assert!(fixture.root.join("d").is_dir());
    assert!(fixture.has("landmarks/nyc.bin"));
    assert!(fixture.has("sheds/nyc/sheds.tsv"));
    assert!(fixture.on_disk("basemap/v4/15/9649/12315.mvt"));
}

#[test]
fn a_downloaded_region_holds_a_new_unit_map_until_its_files_arrive() {
    let first = [
        ("routing/stl.bin", "g1"),
        ("routing/stl.version.json", "v1"),
        ("landmarks/stl.bin", "l1"),
    ];
    let fixture = Fixture::new("pinned", &first, &[("transit-schedule/stl.bin", "s1")]);
    let fetch_and_adopt = |item: &DownloadItem| {
        let body = format!("{} {}", item.path, item.hash);
        let file = fixture.root.join(format!("job-{}", item.hash));
        fs::write(&file, body).expect("a downloaded file");
        fixture
            .store
            .adopt("stl".to_owned(), item.clone(), file.display().to_string())
            .expect("an adopted file");
    };
    fixture.store.pin_region("stl".to_owned(), true);
    let items = fixture
        .store
        .download_list("stl".to_owned(), fixture.now())
        .expect("a list");
    let paths: Vec<&str> = items.iter().map(|item| item.path.as_str()).collect();
    assert_eq!(
        paths,
        vec![
            "routing/stl.bin",
            "routing/stl.version.json",
            "transit-schedule/stl.bin",
            "landmarks/stl.bin"
        ]
    );
    assert_eq!(items[0].url, format!("{BASE}d/g1/routing/stl.bin"));
    items.iter().for_each(fetch_and_adopt);
    let downloads = fixture.store.downloads();
    assert_eq!(downloads.len(), 1);
    assert!(downloads[0].complete && downloads[0].wifi_only);
    assert!(downloads[0].bytes > 0);

    let second = [
        ("routing/stl.bin", "g2"),
        ("routing/stl.version.json", "v1"),
        ("landmarks/stl.bin", "l1"),
    ];
    let status = fixture.deploy(&second);
    assert_eq!(status.regions_to_update, vec!["stl".to_owned()]);
    assert_eq!(status.swept_files, 0);
    let before = fixture.fake.count();
    assert_eq!(
        fixture.read("routing/stl.bin").as_deref(),
        Some(&b"routing/stl.bin g1"[..])
    );
    assert_eq!(fixture.fake.count(), before);

    let items = fixture
        .store
        .download_list("stl".to_owned(), fixture.now())
        .expect("a list");
    assert_eq!(items.len(), 1);
    assert_eq!(
        (items[0].path.as_str(), items[0].hash.as_str()),
        ("routing/stl.bin", "g2")
    );
    let unready = fixture.store.adopt_pending();
    assert_eq!(unready.regions_to_update, vec!["stl".to_owned()]);
    assert!(fixture.on_disk("d/g1/routing/stl.bin"));
    fetch_and_adopt(&items[0]);
    let status = fixture.store.adopt_pending();
    assert_eq!(status.swept_files, 1);
    assert!(status.regions_to_update.is_empty());
    assert!(!fixture.on_disk("d/g1/routing/stl.bin"));
    assert_eq!(
        fixture.read("routing/stl.bin").as_deref(),
        Some(&b"routing/stl.bin g2"[..])
    );

    // A map waits as long as the download does, though the server has dropped the old files.
    let third = [
        ("routing/stl.bin", "g3"),
        ("routing/stl.version.json", "v1"),
        ("landmarks/stl.bin", "l1"),
    ];
    fixture.deploy(&third);
    fixture
        .fake
        .serve(&format!("{BASE}d/g2/routing/stl.bin"), 404, b"");
    for days in [2, 60] {
        fixture.advance(days * 24 * HOUR);
        let status = fixture.store.refresh(fixture.now());
        assert_eq!(status.regions_to_update, vec!["stl".to_owned()]);
        assert_eq!(status.swept_files, 0);
        assert_eq!(
            fixture.read("routing/stl.bin").as_deref(),
            Some(&b"routing/stl.bin g2"[..])
        );
    }

    let items = fixture
        .store
        .download_list("stl".to_owned(), fixture.now())
        .expect("a list");
    items.iter().for_each(fetch_and_adopt);
    let status = fixture.store.adopt_pending();
    assert!(status.regions_to_update.is_empty());
    assert!(!fixture.on_disk("d/g2/routing/stl.bin"));
    assert_eq!(
        fixture.read("routing/stl.bin").as_deref(),
        Some(&b"routing/stl.bin g3"[..])
    );
}

#[test]
fn a_waiting_map_keeps_the_old_download_pinned_and_drops_what_a_later_map_passed_over() {
    let first = [("landmarks/stl.bin", "l1"), ("addresses/stl.bin.gz", "a1")];
    let fixture = Fixture::new("passed-over", &first, &[]);
    fixture.store.pin_region("stl".to_owned(), true);
    let list = || {
        fixture
            .store
            .download_list("stl".to_owned(), fixture.now())
            .expect("a list")
    };
    for item in list() {
        adopt_item(&fixture, "stl", &item, b"first");
    }

    // The next map has no addresses, whose file in force must stay out of eviction's reach.
    fixture.deploy(&[("landmarks/stl.bin", "l2"), ("routing/stl.bin", "g2")]);
    let usage = fixture.store.usage();
    assert_eq!((usage.viewed_bytes, usage.kept_bytes), (0, 0));
    for item in list()
        .iter()
        .filter(|item| item.path == "landmarks/stl.bin")
    {
        adopt_item(&fixture, "stl", item, b"second");
    }
    assert!(fixture.on_disk("d/l2/landmarks/stl.bin"));

    let status = fixture.deploy(&[("landmarks/stl.bin", "l3"), ("routing/stl.bin", "g2")]);
    assert_eq!(status.swept_files, 1);
    assert!(!fixture.on_disk("d/l2/landmarks/stl.bin"));
    assert!(fixture.on_disk("d/l1/landmarks/stl.bin"));
    assert!(fixture.on_disk("d/a1/addresses/stl.bin.gz"));
}

/// Hands a downloaded item to the store as the app's job does.
fn adopt_item(fixture: &Fixture, region: &str, item: &DownloadItem, body: &[u8]) {
    let file = fixture.root.join(format!("job-{}", item.hash));
    fs::write(&file, body).expect("a downloaded file");
    fixture
        .store
        .adopt(region.to_owned(), item.clone(), file.display().to_string())
        .expect("an adopted file");
}

#[test]
fn a_downloaded_feed_s_older_copy_goes_once_its_new_one_lands() {
    let fixture = Fixture::new("feed-copies", &[], &[("sheds/nyc", "s1")]);
    fixture.store.pin_region("nyc".to_owned(), true);
    for item in fixture
        .store
        .download_list("nyc".to_owned(), fixture.now())
        .expect("a list")
    {
        adopt_item(&fixture, "nyc", &item, b"sheds one");
    }
    assert!(fixture.on_disk("d/s1/sheds/nyc/sheds.tsv"));

    fixture
        .fake
        .serve(&feeds_url(), 200, &feed_pointer(&[("sheds/nyc", "s2")]));
    let status = fixture.store.refresh(fixture.advance(HOUR));
    assert_eq!(status.regions_to_update, vec!["nyc".to_owned()]);
    assert!(fixture.on_disk("d/s1/sheds/nyc/sheds.tsv"));
    let items = fixture
        .store
        .download_list("nyc".to_owned(), fixture.now())
        .expect("a list");
    assert_eq!(items.len(), 1);
    adopt_item(&fixture, "nyc", &items[0], b"sheds two");
    assert!(!fixture.on_disk("d/s1/sheds/nyc/sheds.tsv"));
    assert!(fixture.on_disk("d/s2/sheds/nyc/sheds.tsv"));
    assert!(fixture.store.downloads()[0].complete);
}

#[test]
fn a_file_landing_after_its_region_was_removed_is_kept_unpinned() {
    let fixture = Fixture::new("late", &[("landmarks/stl.bin", "l1")], &[]);
    fixture.store.pin_region("stl".to_owned(), true);
    let items = fixture
        .store
        .download_list("stl".to_owned(), fixture.now())
        .expect("a list");
    fixture.store.unpin_region("stl".to_owned());
    adopt_item(&fixture, "stl", &items[0], b"landmarks");
    assert!(fixture.has("landmarks/stl.bin"));
    assert!(fixture.store.downloads().is_empty());
    let usage = fixture.store.usage();
    assert_eq!((usage.pinned_bytes, usage.viewed_bytes), (0, 9));
}

#[test]
fn a_waiting_unit_map_is_put_in_force_when_every_download_is_already_whole() {
    let first = [("landmarks/stl.bin", "l1"), ("trees/stl.bin", "t1")];
    let fixture = Fixture::new("whole", &first, &[]);
    fixture.fake.serve_data("t1", "trees/stl.bin", b"trees one");
    assert!(fixture.read("trees/stl.bin").is_some());
    fixture.store.pin_region("stl".to_owned(), true);
    for item in fixture
        .store
        .download_list("stl".to_owned(), fixture.now())
        .expect("a list")
    {
        adopt_item(&fixture, "stl", &item, b"landmarks");
    }

    let status = fixture.deploy(&[("landmarks/stl.bin", "l1"), ("trees/stl.bin", "t2")]);
    assert!(status.regions_to_update.is_empty());
    assert_eq!(status.swept_files, 1);
    assert!(!fixture.on_disk("d/t1/trees/stl.bin"));
    fixture.fake.serve_data("t2", "trees/stl.bin", b"trees two");
    assert_eq!(
        fixture.read("trees/stl.bin").as_deref(),
        Some(&b"trees two"[..])
    );
    assert!(fixture.has("landmarks/stl.bin"));
}

#[test]
fn only_a_full_disk_evicts_and_a_failed_move_leaves_no_temporary_file() {
    let tiles: Vec<String> = (0..4)
        .map(|x| format!("tiles/canopy/14/{x}/1.webp"))
        .collect();
    let fixture = Fixture::new(
        "write-errors",
        &[("tiles/canopy/14", "c1"), ("routing/nyc.bin", "g1")],
        &[],
    );
    for path in &tiles {
        fixture.fake.serve_data("c1", path, &vec![7; 300 * KB]);
    }
    for path in &tiles[..3] {
        assert!(fixture.read(path).is_some(), "{path}");
    }
    fs::remove_dir_all(fixture.root.join("tmp")).expect("the temporary folder");
    assert!(fixture.read(&tiles[3]).is_some());
    assert!(!fixture.has(&tiles[3]));
    for path in &tiles[..3] {
        assert!(fixture.has(path), "{path}");
    }

    fs::create_dir_all(fixture.root.join("tmp")).expect("the temporary folder");
    fs::write(fixture.root.join("d/g1"), b"in the way").expect("a blocking file");
    fixture
        .fake
        .serve_data("g1", "routing/nyc.bin", &vec![1; 2 * KB]);
    assert!(fixture.store.read("routing/nyc.bin".to_owned()).is_err());
    assert_eq!(
        fs::read_dir(fixture.root.join("tmp"))
            .expect("the temporary folder")
            .count(),
        0
    );
    fs::remove_file(fixture.root.join("d/g1")).expect("the blocking file");
    assert!(fixture.read("routing/nyc.bin").is_some());
}

#[test]
fn a_downloaded_region_s_bins_survive_a_look_at_another_season() {
    let fixture = Fixture::new(
        "pinned-season",
        &[
            ("routing/shade", "rb"),
            ("routing/shade/nyc/1.bin", "r1"),
            ("routing/shade/nyc/2.bin", "r2"),
        ],
        &[],
    );
    let table = br#"[{"index":1,"season":0},{"index":2,"season":3}]"#;
    fixture
        .fake
        .serve_data("rb", "routing/shade/nyc/bins.json", table);
    fixture
        .fake
        .serve_data("r2", "routing/shade/nyc/2.bin", b"summer");
    fixture.store.pin_region("nyc".to_owned(), true);
    let items = fixture
        .store
        .download_list("nyc".to_owned(), fixture.now())
        .expect("a list");
    let paths: Vec<&str> = items.iter().map(|item| item.path.as_str()).collect();
    assert_eq!(paths, vec!["routing/shade/nyc/1.bin"]);
    adopt_item(&fixture, "nyc", &items[0], b"winter");
    assert!(fixture.store.downloads()[0].complete);

    assert!(fixture.read("routing/shade/nyc/2.bin").is_some());
    assert!(fixture.has("routing/shade/nyc/1.bin"));
    assert!(fixture.store.downloads()[0].complete);
}

#[test]
fn a_file_fetched_across_a_new_unit_map_is_dropped_and_read_again_under_it() {
    let fixture = Fixture::new("crossed", &[("trees/nyc.bin", "t1")], &[]);
    fixture.fake.serve_data("t1", "trees/nyc.bin", b"trees one");
    fixture.fake.serve_data("t2", "trees/nyc.bin", b"trees two");
    let store = Arc::clone(&fixture.store);
    let fake = Arc::clone(&fixture.fake);
    let later = fixture.now() + HOUR;
    fixture.fake.during.lock().unwrap().insert(
        format!("{BASE}d/t1/trees/nyc.bin"),
        Box::new(move || {
            fake.serve(&unit_map_url(), 200, &unit_map(&[("trees/nyc.bin", "t2")]));
            store.refresh(later);
        }),
    );
    assert_eq!(
        fixture.read("trees/nyc.bin").as_deref(),
        Some(&b"trees two"[..])
    );
    assert!(!fixture.on_disk("d/t1/trees/nyc.bin"));
    assert_eq!(
        fixture.store.lock().data_keys(),
        vec![("d/t2/trees/nyc.bin".to_owned(), "t2".to_owned())]
    );
}

#[test]
fn leaving_a_region_stops_its_graph_download_and_no_other() {
    let fixture = Fixture::new(
        "cancel",
        &[("routing/nyc.bin", "g1"), ("routing/stl.bin", "s1")],
        &[],
    );
    fixture
        .fake
        .serve_data("g1", "routing/nyc.bin", b"nyc graph");
    fixture
        .fake
        .serve_data("s1", "routing/stl.bin", b"stl graph");
    fixture.fake.delay_ms.store(2000, Ordering::Relaxed);
    let reader = |path: &'static str| {
        let store = Arc::clone(&fixture.store);
        thread::spawn(move || store.read(path.to_owned()))
    };
    let (nyc, stl) = (reader("routing/nyc.bin"), reader("routing/stl.bin"));
    thread::sleep(Duration::from_millis(200));
    let asked = std::time::Instant::now();
    fixture.store.cancel_downloads("nyc".to_owned());
    assert_eq!(nyc.join().expect("a reader"), Err(ScenicError::Cancelled));
    assert!(asked.elapsed() < Duration::from_millis(500));
    assert_eq!(
        stl.join().expect("a reader").expect("a read").as_deref(),
        Some(&b"stl graph"[..])
    );
    assert_eq!(
        fs::read_dir(fixture.root.join("tmp"))
            .expect("the temporary folder")
            .count(),
        0
    );
    fixture.fake.delay_ms.store(0, Ordering::Relaxed);
    assert_eq!(
        fixture.read("routing/nyc.bin").as_deref(),
        Some(&b"nyc graph"[..])
    );
}

#[test]
fn a_basemap_tile_over_a_region_is_kept_without_its_query_and_others_pass_through() {
    let fixture = Fixture::new("basemap", &[], &[]);
    let over = "https://api.protomaps.com/tiles/v4/15/9649/12315.mvt";
    fixture
        .fake
        .serve(&format!("{over}?key=one"), 200, b"midtown");
    let first = fixture
        .store
        .basemap_tile(format!("{over}?key=one"))
        .expect("a tile");
    assert_eq!(first.body, b"midtown");
    let again = fixture
        .store
        .basemap_tile(format!("{over}?key=two"))
        .expect("a tile");
    assert_eq!(
        (again.status, again.body.as_slice()),
        (200, &b"midtown"[..])
    );
    assert_eq!(fixture.fake.count_of(&format!("{over}?key=two")), 0);
    assert!(fixture.on_disk("basemap/v4/15/9649/12315.mvt"));

    for elsewhere in [
        "https://api.protomaps.com/tiles/v4/15/17000/11000.mvt?key=one",
        "https://api.protomaps.com/tiles/v4.json?key=one",
    ] {
        fixture.fake.serve(elsewhere, 200, b"sea");
        for _ in 0..2 {
            fixture
                .store
                .basemap_tile(elsewhere.to_owned())
                .expect("a pass-through");
        }
        assert_eq!(fixture.fake.count_of(elsewhere), 2);
    }
    assert_eq!(fixture.store.usage().viewed_bytes, 7);
}

#[test]
fn clearing_the_viewed_keeps_kept_and_pinned_files_and_usage_matches_the_disk() {
    let fixture = Fixture::new(
        "clear",
        &[
            ("routing/nyc.bin", "g1"),
            ("trees/nyc.bin", "t1"),
            ("landmarks/nyc.bin", "l1"),
        ],
        &[],
    );
    fixture
        .fake
        .serve_data("g1", "routing/nyc.bin", &vec![1; 3 * KB]);
    fixture
        .fake
        .serve_data("t1", "trees/nyc.bin", &vec![2; 5 * KB]);
    fixture
        .fake
        .serve_data("l1", "landmarks/nyc.bin", &vec![3; 7 * KB]);
    fixture.store.pin_region("nyc".to_owned(), false);
    for path in ["routing/nyc.bin", "trees/nyc.bin", "landmarks/nyc.bin"] {
        assert!(fixture.read(path).is_some(), "{path}");
    }
    let usage = fixture.store.usage();
    assert_eq!(usage.viewed_bytes, 5 * KB as u64);
    assert_eq!(usage.pinned_bytes, 10 * KB as u64);
    assert_eq!(fixture.store.usage_text().as_deref(), Some("under 1 MB"));

    fixture.store.clear_viewed();
    assert!(!fixture.has("trees/nyc.bin"));
    assert!(fixture.has("routing/nyc.bin"));
    assert!(fixture.has("landmarks/nyc.bin"));
    let usage = fixture.store.usage();
    assert_eq!(usage.viewed_bytes, 0);
    assert_eq!(fixture.store.usage_text(), None);
    assert_eq!(
        usage.viewed_bytes + usage.kept_bytes + usage.pinned_bytes,
        fixture.disk_bytes()
    );
}

#[test]
fn readers_at_first_launch_wait_for_the_first_pointer_read() {
    let root = std::env::temp_dir().join(format!("scenic-store-first-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let fake = Arc::new(Fake::default());
    fake.serve(&unit_map_url(), 200, &unit_map(&[("art/nyc.bin", "a1")]));
    fake.serve(&feeds_url(), 200, &feed_pointer(&[]));
    fake.serve_data("a1", "art/nyc.bin", b"art");
    fake.delay_ms.store(100, Ordering::Relaxed);
    let store = Store::open(
        root.display().to_string(),
        Arc::clone(&fake) as Arc<dyn Transport>,
        regions(),
    )
    .expect("a store");
    let readers: Vec<_> = (0..3)
        .map(|_| {
            let store = Arc::clone(&store);
            thread::spawn(move || store.read("art/nyc.bin".to_owned()).expect("a read"))
        })
        .collect();
    for reader in readers {
        assert_eq!(
            reader.join().expect("a reader").as_deref(),
            Some(&b"art"[..])
        );
    }
    assert_eq!(fake.count_of(&unit_map_url()), 1);
}

#[test]
fn a_launch_offline_fails_reads_until_the_unit_map_comes_then_reads() {
    let root = std::env::temp_dir().join(format!("scenic-store-retry-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let fake = Arc::new(Fake::default());
    fake.serve(&unit_map_url(), 200, &unit_map(&[("art/nyc.bin", "a1")]));
    fake.serve(&feeds_url(), 200, &feed_pointer(&[]));
    fake.serve_data("a1", "art/nyc.bin", b"art");
    fake.offline.store(true, Ordering::Relaxed);
    let clock = Arc::new(AtomicI64::new(START));
    let read_clock = Arc::clone(&clock);
    let store = Store::open_with(
        &root,
        Arc::clone(&fake) as Arc<dyn Transport>,
        regions(),
        Box::new(move || read_clock.load(Ordering::Relaxed)),
        Limits { scale: 1024 },
    )
    .expect("a store");
    let read = || store.read("art/nyc.bin".to_owned());
    assert!(matches!(read(), Err(ScenicError::Fetch { .. })));
    assert!(store.download_list("nyc".to_owned(), START).is_err());
    assert_eq!(fake.count_of(&unit_map_url()), 1);

    fake.offline.store(false, Ordering::Relaxed);
    assert!(read().is_err());
    assert_eq!(fake.count_of(&unit_map_url()), 1);
    clock.fetch_add(POINTER_RETRY_MS, Ordering::Relaxed);
    assert_eq!(read().expect("a read").as_deref(), Some(&b"art"[..]));
    assert_eq!(fake.count_of(&unit_map_url()), 2);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_file_cut_short_on_disk_is_fetched_again() {
    let fixture = Fixture::new("cut", &[("trees/nyc.bin", "t1")], &[]);
    fixture.fake.serve_data("t1", "trees/nyc.bin", b"trees");
    assert_eq!(
        fixture.read("trees/nyc.bin").as_deref(),
        Some(&b"trees"[..])
    );
    let before = fixture.fake.count();
    // What a power cut can leave: the name in place over part of the bytes.
    fs::write(fixture.root.join("d/t1/trees/nyc.bin"), b"tre").expect("the cut file");
    assert_eq!(
        fixture.read("trees/nyc.bin").as_deref(),
        Some(&b"trees"[..])
    );
    assert_eq!(fixture.fake.count(), before + 1);
}

#[test]
fn a_full_cache_sweeps_to_nine_tenths_so_the_next_file_sweeps_nothing() {
    let tiles: Vec<String> = (0..12)
        .map(|x| format!("tiles/canopy/14/{x}/1.webp"))
        .collect();
    let fixture = Fixture::new("tenth", &[("tiles/canopy/14", "c1")], &[]);
    for path in &tiles {
        fixture.fake.serve_data("c1", path, &vec![7; 100 * KB]);
    }
    for path in &tiles[..11] {
        fixture.advance(MINUTE);
        assert!(fixture.read(path).is_some());
    }
    // 1100 KB over a 1024 KB cap goes down to 900 KB, under the 921.6 KB mark.
    assert!(!fixture.has(&tiles[0]));
    assert!(!fixture.has(&tiles[1]));
    assert_eq!(fixture.store.usage().viewed_bytes, 900 * KB as u64);
    fixture.advance(MINUTE);
    assert!(fixture.read(&tiles[11]).is_some());
    assert!(fixture.has(&tiles[2]));
    assert_eq!(fixture.store.usage().viewed_bytes, 1000 * KB as u64);
}

#[test]
fn a_file_adopted_while_a_reader_looks_never_lands_without_its_row() {
    let fixture = Fixture::new("adopt-race", &[("trees/nyc.bin", "t1")], &[]);
    fixture.fake.offline.store(true, Ordering::Relaxed);
    let key = "d/t1/trees/nyc.bin";
    let item = DownloadItem {
        path: "trees/nyc.bin".to_owned(),
        hash: "t1".to_owned(),
        url: format!("{BASE}{key}"),
    };
    for _ in 0..200 {
        fixture.store.clear_viewed();
        thread::scope(|scope| {
            let adopter = scope.spawn(|| adopt_item(&fixture, "nyc", &item, b"trees"));
            while !adopter.is_finished() {
                let _ = fixture.store.read("trees/nyc.bin".to_owned());
            }
        });
        assert!(
            !fixture.on_disk(key) || fixture.store.lock().entry(key).is_some(),
            "a file no row counts"
        );
    }
}

#[test]
fn a_ledger_sqlite_cannot_read_is_started_over_with_its_files_deleted() {
    let root = std::env::temp_dir().join(format!("scenic-store-corrupt-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let fake = Arc::new(Fake::default());
    fake.serve(&unit_map_url(), 200, &unit_map(&[("art/nyc.bin", "a1")]));
    fake.serve(&feeds_url(), 200, &feed_pointer(&[]));
    fake.serve_data("a1", "art/nyc.bin", b"art");
    let open = || {
        Store::open_with(
            &root,
            Arc::clone(&fake) as Arc<dyn Transport>,
            regions(),
            Box::new(|| START),
            Limits { scale: 1024 },
        )
    };
    let store = open().expect("a store");
    assert!(
        store
            .read("art/nyc.bin".to_owned())
            .expect("a read")
            .is_some()
    );
    drop(store);
    assert!(root.join("d/a1/art/nyc.bin").is_file());
    for suffix in ["-wal", "-shm"] {
        let _ = fs::remove_file(root.join(format!("{LEDGER}{suffix}")));
    }
    fs::write(root.join(LEDGER), vec![0xab; 4096]).expect("a corrupt ledger");

    let store = open().expect("a store over a fresh ledger");
    assert!(!root.join("d/a1/art/nyc.bin").exists());
    assert!(!store.has("art/nyc.bin".to_owned()));
    assert_eq!(
        store
            .read("art/nyc.bin".to_owned())
            .expect("a read")
            .as_deref(),
        Some(&b"art"[..])
    );
    drop(store);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_feed_read_without_the_feed_pointer_fails_until_the_pointer_comes() {
    let fixture = Fixture::new("no-feeds", &[], &[]);
    let root = fixture.root.join("second");
    let fake = Arc::new(Fake::default());
    fake.serve(&unit_map_url(), 200, &unit_map(&[]));
    fake.serve(&feeds_url(), 503, b"");
    let clock = Arc::new(AtomicI64::new(START));
    let read_clock = Arc::clone(&clock);
    let store = Store::open_with(
        &root,
        Arc::clone(&fake) as Arc<dyn Transport>,
        regions(),
        Box::new(move || read_clock.load(Ordering::Relaxed)),
        Limits { scale: 1024 },
    )
    .expect("a store");
    store.refresh(START);
    let read = || store.read("sheds/nyc/sheds.tsv".to_owned());
    assert!(matches!(read(), Err(ScenicError::Fetch { .. })));
    let tries = fake.count_of(&feeds_url());
    assert!(matches!(read(), Err(ScenicError::Fetch { .. })));
    assert_eq!(fake.count_of(&feeds_url()), tries);

    fake.serve(&feeds_url(), 200, &feed_pointer(&[("sheds/nyc", "s1")]));
    fake.serve_data("s1", "sheds/nyc/sheds.tsv", b"sheds");
    clock.fetch_add(POINTER_RETRY_MS, Ordering::Relaxed);
    assert_eq!(read().expect("a read").as_deref(), Some(&b"sheds"[..]));
    // With the pointer read, a feed it doesn't name is simply absent.
    assert_eq!(store.read("sheds/stl/sheds.tsv".to_owned()), Ok(None));
}
