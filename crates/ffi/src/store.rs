//! The apps' offline store: every data file and basemap tile the map reads, kept on disk under a
//! SQLite ledger with the web service worker's caps, sweeps and season rule
//! (`web/src/sw/worker.ts`; the rules themselves are `scenic_core::store_policy`).
//!
//! The store owns the policy and the app moves the bytes: [`Store::open`] takes the app's
//! [`Transport`], and every read that misses the disk goes through it. [`Store`] implements
//! [`DataFiles`], so [`Overlays::over_store`] draws from it. The background download job is the
//! one exception, since the OS runs it outside any call of ours: it takes
//! [`Store::download_list`] and hands each finished file back through [`Store::adopt`].
//!
//! On disk under the root: `ledger.sqlite`, `d/<hash>/<path>` for data files (the server's key),
//! `basemap/v<N>/<z>/<x>/<y>.<ext>` for Protomaps tiles, and `tmp/` for partial downloads.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, ErrorCode, OptionalExtension, params};
use scenic_core::store_policy::{
    self as policy, Bounds, DEFAULT_COVERAGE, FeedPointer, KEPT_CAP_BYTES, StoreClass, Stored,
};
use scenic_core::{DATA_GENERATION, DATA_HOST, data_index_urls, unit_of};
use serde_json::json;

use crate::error::ScenicError;
use crate::overlays::{DataFiles, DataVersions, Overlays, RegionInfo};

const SCHEMA_VERSION: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE entries (
  key     TEXT PRIMARY KEY,
  class   INTEGER NOT NULL,
  unit    TEXT,
  hash    TEXT,
  bytes   INTEGER NOT NULL,
  missing INTEGER NOT NULL DEFAULT 0,
  used_at INTEGER NOT NULL
);
CREATE INDEX entries_by_age ON entries (class, used_at);
CREATE TABLE pins (region TEXT NOT NULL, path TEXT NOT NULL, PRIMARY KEY (region, path));
CREATE TABLE meta (key TEXT PRIMARY KEY, value BLOB NOT NULL);
";

// A read moves an entry's last use at most this often, so a busy pan doesn't write per tile.
const TOUCH_AFTER_MS: i64 = 10 * 60 * 1000;
const POINTER_EVERY_MS: i64 = 60 * 60 * 1000;
// With a stored copy to fall back on, the network gets this long (`policy.ts` NETWORK_WAIT_MS).
const NETWORK_WAIT_MS: u32 = 3000;
const FULL_WAIT_MS: u32 = 30_000;
// With no unit map, a read tries the pointers again after this, doubling to the cap.
const POINTER_RETRY_MS: i64 = 5_000;
const POINTER_RETRY_MAX_MS: i64 = 5 * 60 * 1000;
const FEED_POINTER: &str = "live/feeds.json";
const LEDGER: &str = "ledger.sqlite";

/// An HTTP answer: the status and, for a 200, the body.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HttpReply {
    /// The HTTP status.
    pub status: u16,
    /// The body, for a 200.
    pub body: Vec<u8>,
}

/// Receives byte counts as a file downloads.
#[uniffi::export(with_foreign)]
pub trait ProgressListener: Send + Sync {
    /// `total` is None until the server says.
    fn progress(&self, path: String, received: u64, total: Option<u64>);
}

/// Hears that the store stopped a download.
#[uniffi::export(with_foreign)]
pub trait CancelListener: Send + Sync {
    /// Stops the download at once.
    fn cancel(&self);
}

/// The store's say over one download in flight: the transport registers how to stop it.
#[derive(uniffi::Object, Default)]
pub struct DownloadCancel {
    cancelled: std::sync::atomic::AtomicBool,
    listeners: Mutex<Vec<Arc<dyn CancelListener>>>,
}

impl std::fmt::Debug for DownloadCancel {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DownloadCancel")
            .field("cancelled", &self.is_cancelled())
            .finish_non_exhaustive()
    }
}

#[uniffi::export]
impl DownloadCancel {
    /// A download not yet stopped.
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Stops the download: calls every registered listener once.
    pub fn cancel(&self) {
        let listeners = {
            let mut listeners = self
                .listeners
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            self.cancelled.store(true, Ordering::SeqCst);
            std::mem::take(&mut *listeners)
        };
        for listener in listeners {
            listener.cancel();
        }
    }

    /// Whether the store stopped the download.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Calls `listener` when the store stops the download, at once if it already has.
    pub fn on_cancel(&self, listener: Arc<dyn CancelListener>) {
        let mut listeners = self
            .listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.is_cancelled() {
            drop(listeners);
            listener.cancel();
        } else {
            listeners.push(listener);
        }
    }
}

/// How the store reaches the network; implemented by each app.
#[uniffi::export(with_foreign)]
pub trait Transport: Send + Sync {
    /// GETs `url` into memory, waiting at most `timeout_ms` for the answer; a failure to connect is an error.
    fn get(&self, url: String, timeout_ms: u32) -> Result<HttpReply, ScenicError>;
    /// GETs `url` into the file `to`, reporting progress; returns the status, the file written only on 200.
    /// Stops when `cancel` says so (register with [`DownloadCancel::on_cancel`]), failing with
    /// [`ScenicError::Cancelled`].
    fn download(
        &self,
        url: String,
        to: String,
        progress: Option<Arc<dyn ProgressListener>>,
        cancel: Arc<DownloadCancel>,
    ) -> Result<u16, ScenicError>;
    /// The size a HEAD of `url` reports, or None.
    fn size(&self, url: String) -> Option<u64>;
}

/// What a refresh found and did.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct StoreStatus {
    /// Neither pointer could be read from the network on this refresh.
    pub offline: bool,
    /// A newer data generation is published; the app should say "Update the app for newer map data".
    pub newer_generation: bool,
    /// Files the refresh deleted.
    pub swept_files: u32,
    /// Bytes the refresh deleted.
    pub swept_bytes: u64,
    /// Regions whose download now lacks files, each to be handed to the download job.
    pub regions_to_update: Vec<String>,
}

/// The bytes on disk, by what holds them there.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct StoreUsage {
    /// Viewed files no download pins.
    pub viewed_bytes: u64,
    /// Routing, search and feed files no download pins.
    pub kept_bytes: u64,
    /// Files a downloaded region pins.
    pub pinned_bytes: u64,
}

/// One file the download job fetches.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DownloadItem {
    /// The data path, such as `routing/nyc.bin`.
    pub path: String,
    /// The unit hash it is fetched under.
    pub hash: String,
    /// Where to fetch it.
    pub url: String,
}

/// A region the person downloaded.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RegionDownload {
    /// The region id.
    pub region: String,
    /// Every listed file is on disk under the hashes in force.
    pub complete: bool,
    /// The bytes of its files on disk.
    pub bytes: u64,
    /// Whether the job waits for Wi-Fi.
    pub wifi_only: bool,
}

/// The pointers in force, beside the ledger they index.
struct Ledger {
    connection: Connection,
    units: Option<scenic_core::DataIndex>,
    pending: Option<scenic_core::DataIndex>,
    feeds: FeedPointer,
}

/// A stored file found or fetched: on disk, or in memory only when the disk refused it.
struct Got {
    file: Option<PathBuf>,
    bytes: Option<Vec<u8>>,
}

impl Got {
    fn bytes(self) -> Result<Vec<u8>, ScenicError> {
        match (self.bytes, self.file) {
            (Some(bytes), _) => Ok(bytes),
            (None, Some(file)) => fs::read(&file).map_err(|error| read_error(&file, error)),
            (None, None) => Ok(Vec::new()),
        }
    }
}

/// What the network answered for a data file.
enum Fetched {
    Bytes(Vec<u8>),
    File(PathBuf),
    Status(u16),
}

/// What looking up a data file under one hash found.
enum Lookup {
    /// On disk, or fetched and kept (or handed back unkept when the disk refused it).
    Found(Got),
    /// A 404: remembered, or (`now`) just answered by the network.
    Missing { now: bool },
    /// Fetched under a hash no pointer names any more, and discarded.
    Stale,
}

/// Where a fetched file went.
enum Placed {
    Kept(PathBuf),
    /// No pointer names its hash any more, so it was deleted.
    Stale,
}

/// A stored entry's state.
struct Entry {
    missing: bool,
    bytes: u64,
}

/// The reads of the pointers made while no unit map was stored.
#[derive(Default)]
struct PointerTries {
    last_at: Option<i64>,
    failures: u32,
}

impl PointerTries {
    /// Whether another try is due at `now`: the wait doubles with each failure, up to a cap.
    fn due(&self, now: i64) -> bool {
        let doublings = self.failures.saturating_sub(1).min(6);
        let wait = (POINTER_RETRY_MS << doublings).min(POINTER_RETRY_MAX_MS);
        self.last_at.is_none_or(|at| now - at >= wait)
    }
}

/// The caps, divided by `scale` so the tests can fill them with small files.
#[derive(Clone, Copy)]
struct Limits {
    scale: u64,
}

/// The offline store: data files and basemap tiles on disk, with the ledger that bounds them.
#[derive(uniffi::Object)]
pub struct Store {
    root: PathBuf,
    transport: Arc<dyn Transport>,
    regions: Vec<RegionInfo>,
    bounds: Vec<Bounds>,
    ledger: Mutex<Ledger>,
    // One lock per key being fetched, so two readers of a key share one fetch.
    fetching: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    touched: Mutex<HashMap<String, i64>>,
    clock: Box<dyn Fn() -> i64 + Send + Sync>,
    pointer_file: Option<PathBuf>,
    // The reads of the pointers made for want of a unit map; held while one runs, so readers wait.
    pointers_tried: Mutex<PointerTries>,
    // The same for want of a feed pointer.
    feeds_tried: Mutex<PointerTries>,
    temp_count: AtomicU64,
    // Bumped whenever a different feed pointer is adopted, so readers of feeds know to read again.
    feeds_version: AtomicU64,
    // The same for unit maps.
    units_version: AtomicU64,
    // The downloads in flight, by data path, so leaving a region can stop its own.
    downloads: Mutex<Vec<(String, Arc<DownloadCancel>)>>,
    limits: Limits,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Store")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

fn ledger_error(error: rusqlite::Error) -> ScenicError {
    ScenicError::Read {
        path: LEDGER.to_owned(),
        reason: error.to_string(),
    }
}

fn read_error(path: &Path, error: std::io::Error) -> ScenicError {
    ScenicError::Read {
        path: path.display().to_string(),
        reason: error.to_string(),
    }
}

fn system_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

fn class_code(class: StoreClass) -> i64 {
    match class {
        StoreClass::Kept => 0,
        StoreClass::Viewed => 1,
    }
}

/// Whether a feed path is a timetable, whose old copy outlives a new one until it parses.
fn is_timetable(path: &str) -> bool {
    path.starts_with("transit-schedule/") || path.starts_with("ferry-schedule/")
}

/// The data path of a `d/<hash>/<path>` key; None for a basemap key.
fn path_of(key: &str) -> Option<&str> {
    key.strip_prefix("d/")?
        .split_once('/')
        .map(|(_, path)| path)
}

/// Whether eviction passes over `key`: a graph, or a path a download pins.
fn is_exempt(key: &str, pinned: &HashSet<String>) -> bool {
    path_of(key).is_some_and(|path| policy::is_graph(path) || pinned.contains(path))
}

/// Large by nature, so streamed to a file with progress rather than read into memory.
fn is_large(path: &str) -> bool {
    ["routing/", "search/", "addresses/"]
        .iter()
        .any(|dir| path.starts_with(dir))
}

impl Ledger {
    fn open(path: &Path) -> rusqlite::Result<(Self, bool)> {
        let connection = Connection::open(path)?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        let recreated = version != SCHEMA_VERSION;
        if recreated {
            connection.execute_batch(&format!(
                "DROP TABLE IF EXISTS entries; DROP TABLE IF EXISTS pins; \
                 DROP TABLE IF EXISTS meta; {SCHEMA} PRAGMA user_version = {SCHEMA_VERSION};"
            ))?;
        }
        let mut ledger = Self {
            connection,
            units: None,
            pending: None,
            feeds: FeedPointer::default(),
        };
        ledger.units = ledger
            .meta("pointer")
            .and_then(|bytes| scenic_core::DataIndex::parse(&bytes).ok());
        ledger.pending = ledger
            .meta("pending_pointer")
            .and_then(|bytes| scenic_core::DataIndex::parse(&bytes).ok());
        ledger.feeds = ledger
            .meta("feeds")
            .and_then(|bytes| FeedPointer::parse(&bytes).ok())
            .unwrap_or_default();
        Ok((ledger, recreated))
    }

    fn meta(&self, key: &str) -> Option<Vec<u8>> {
        self.connection
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()
            .ok()
            .flatten()
    }

    fn meta_number(&self, key: &str) -> Option<i64> {
        String::from_utf8(self.meta(key)?).ok()?.parse().ok()
    }

    fn set_meta(&self, key: &str, value: &[u8]) {
        let _ = self.connection.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
            params![key, value],
        );
    }

    fn delete_meta(&self, key: &str) {
        let _ = self
            .connection
            .execute("DELETE FROM meta WHERE key = ?1", [key]);
    }

    fn meta_keys(&self, prefix: &str) -> Vec<String> {
        let pattern = format!("{prefix}*");
        self.strings("SELECT key FROM meta WHERE key GLOB ?1", &pattern)
    }

    fn strings(&self, sql: &str, argument: &str) -> Vec<String> {
        let Ok(mut statement) = self.connection.prepare(sql) else {
            return Vec::new();
        };
        statement
            .query_map([argument], |row| row.get(0))
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    fn entry(&self, key: &str) -> Option<Entry> {
        self.connection
            .query_row(
                "SELECT missing, bytes FROM entries WHERE key = ?1",
                [key],
                |row| {
                    Ok(Entry {
                        missing: row.get::<_, i64>(0)? != 0,
                        bytes: row.get::<_, i64>(1)?.try_into().unwrap_or(0),
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    /// Writes an entry's row; false when the ledger refused it.
    fn record(&self, key: &str, path: Option<&str>, bytes: u64, missing: bool, now: i64) -> bool {
        let class = path.map_or(StoreClass::Viewed, policy::store_class);
        let hash = key
            .strip_prefix("d/")
            .and_then(|rest| rest.split_once('/'))
            .map(|(hash, _)| hash);
        self.connection
            .execute(
                "INSERT OR REPLACE INTO entries (key, class, unit, hash, bytes, missing, used_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    key,
                    class_code(class),
                    path.map(unit_of),
                    hash,
                    bytes as i64,
                    i64::from(missing),
                    now
                ],
            )
            .is_ok()
    }

    fn touch(&self, key: &str, now: i64) {
        let _ = self.connection.execute(
            "UPDATE entries SET used_at = ?2 WHERE key = ?1",
            params![key, now],
        );
    }

    fn pinned(&self) -> HashSet<String> {
        self.strings("SELECT path FROM pins WHERE ?1 = ?1", "")
            .into_iter()
            .collect()
    }

    fn pinned_regions(&self) -> Vec<String> {
        self.meta_keys("pin/")
            .into_iter()
            .filter_map(|key| key.strip_prefix("pin/").map(str::to_owned))
            .collect()
    }

    /// Every stored file `(key, class, bytes)`, oldest first; remembered 404s left out.
    fn files(&self, class: Option<StoreClass>) -> Vec<(String, StoreClass, u64)> {
        // A class of its own keeps to the (class, used_at) index.
        let (sql, wanted) = match class {
            Some(class) => (
                "SELECT key, class, bytes FROM entries WHERE class = ?1 AND missing = 0 \
                 ORDER BY used_at, key",
                class_code(class),
            ),
            None => (
                "SELECT key, class, bytes FROM entries WHERE missing = 0 AND ?1 = ?1 \
                 ORDER BY used_at, key",
                0,
            ),
        };
        let Ok(mut statement) = self.connection.prepare(sql) else {
            return Vec::new();
        };
        statement
            .query_map([wanted], |row| {
                let class = if row.get::<_, i64>(1)? == 0 {
                    StoreClass::Kept
                } else {
                    StoreClass::Viewed
                };
                Ok((row.get(0)?, class, row.get::<_, i64>(2)? as u64))
            })
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    /// Every data entry `(key, hash)`, remembered 404s included.
    fn data_keys(&self) -> Vec<(String, String)> {
        let Ok(mut statement) = self
            .connection
            .prepare("SELECT key, hash FROM entries WHERE hash IS NOT NULL")
        else {
            return Vec::new();
        };
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    /// The files of `class` a download pins or that are a graph, `(key, bytes)`: never evicted.
    fn exempt_files(&self, class: StoreClass, pinned: &HashSet<String>) -> Vec<(String, u64)> {
        let Ok(mut statement) = self.connection.prepare(
            "SELECT key, bytes FROM entries WHERE class = ?1 AND missing = 0 AND hash IS NOT NULL \
             AND (key GLOB 'd/*/routing/*.bin' \
               OR substr(key, length(hash) + 4) IN (SELECT path FROM pins))",
        ) else {
            return Vec::new();
        };
        statement
            .query_map([class_code(class)], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as u64))
            })
            .map(|rows| {
                rows.filter_map(Result::ok)
                    .filter(|(key, _)| is_exempt(key, pinned))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The oldest files of `class`, `(key, bytes)`, until those not `exempt` hold `wanted` bytes.
    fn oldest(
        &self,
        class: StoreClass,
        wanted: u64,
        exempt: impl Fn(&str) -> bool,
    ) -> Vec<(String, u64)> {
        let Ok(mut statement) = self.connection.prepare(
            "SELECT key, bytes FROM entries WHERE class = ?1 AND missing = 0 ORDER BY used_at, key",
        ) else {
            return Vec::new();
        };
        let Ok(mut rows) = statement.query([class_code(class)]) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        let mut gathered = 0;
        while gathered < wanted
            && let Ok(Some(row)) = rows.next()
        {
            let (Ok(key), Ok(bytes)) = (row.get::<_, String>(0), row.get::<_, i64>(1)) else {
                continue;
            };
            if !exempt(&key) {
                gathered += bytes as u64;
            }
            found.push((key, bytes as u64));
        }
        found
    }

    /// The bytes on disk by what holds them there, summed in the ledger.
    fn usage(&self) -> StoreUsage {
        self.connection
            .query_row(
                "SELECT COALESCE(SUM(CASE WHEN pinned THEN bytes END), 0), \
                   COALESCE(SUM(CASE WHEN NOT pinned AND class = ?1 THEN bytes END), 0), \
                   COALESCE(SUM(CASE WHEN NOT pinned AND class <> ?1 THEN bytes END), 0) \
                 FROM (SELECT bytes, class, hash IS NOT NULL \
                   AND substr(key, length(hash) + 4) IN (SELECT path FROM pins) AS pinned \
                   FROM entries WHERE missing = 0)",
                [class_code(StoreClass::Kept)],
                |row| {
                    Ok(StoreUsage {
                        pinned_bytes: row.get::<_, i64>(0)? as u64,
                        kept_bytes: row.get::<_, i64>(1)? as u64,
                        viewed_bytes: row.get::<_, i64>(2)? as u64,
                    })
                },
            )
            .unwrap_or_default()
    }

    fn class_bytes(&self, class: StoreClass) -> u64 {
        self.connection
            .query_row(
                "SELECT COALESCE(SUM(bytes), 0) FROM entries WHERE class = ?1 AND missing = 0",
                [class_code(class)],
                |row| row.get::<_, i64>(0),
            )
            .map_or(0, |bytes| bytes as u64)
    }

    /// The hash a data path is stored under: the unit map in force, else the feed pointer.
    fn hash_of(&self, path: &str, units: Option<&scenic_core::DataIndex>) -> Option<String> {
        let unit = unit_of(path);
        units
            .and_then(|units| units.units.get(&unit).cloned())
            .or_else(|| {
                policy::is_feed(path)
                    .then(|| self.feeds.hash(&unit).map(str::to_owned))
                    .flatten()
            })
    }

    /// Whether the unit map in force, the waiting one or the feed pointer still names `hash`
    /// for `path`.
    fn wanted(&self, path: &str, hash: &str) -> bool {
        [self.units.as_ref(), self.pending.as_ref()]
            .into_iter()
            .any(|units| self.hash_of(path, units).as_deref() == Some(hash))
    }

    fn base(&self) -> String {
        self.units
            .as_ref()
            .map_or_else(|| DATA_HOST.to_owned(), |units| units.base.clone())
    }
}

/// Moves `from` to `to`, copying when a rename cannot cross file systems.
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    let make_folder = || to.parent().map_or(Ok(()), fs::create_dir_all);
    make_folder()?;
    let mut renamed = fs::rename(from, to);
    // A sweep emptying the folder may delete it between its making and the rename.
    if renamed
        .as_ref()
        .is_err_and(|error| error.kind() == ErrorKind::NotFound)
        && from.exists()
    {
        make_folder()?;
        renamed = fs::rename(from, to);
    }
    if renamed.is_err() {
        fs::copy(from, to)?;
        fs::remove_file(from)?;
    }
    Ok(())
}

impl Store {
    fn open_with(
        root: &Path,
        transport: Arc<dyn Transport>,
        regions: Vec<RegionInfo>,
        clock: Box<dyn Fn() -> i64 + Send + Sync>,
        limits: Limits,
    ) -> Result<Arc<Self>, ScenicError> {
        fs::create_dir_all(root).map_err(|error| read_error(root, error))?;
        let temp = root.join("tmp");
        let _ = fs::remove_dir_all(&temp);
        fs::create_dir_all(&temp).map_err(|error| read_error(&temp, error))?;
        let ledger_file = root.join(LEDGER);
        let (ledger, recreated) = match Ledger::open(&ledger_file) {
            Ok(opened) => opened,
            // A corrupt ledger would fail every launch: start over with an empty one. A busy or
            // unwritable one is left for the next launch.
            Err(error)
                if matches!(
                    error.sqlite_error_code(),
                    Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
                ) =>
            {
                for suffix in ["", "-wal", "-shm"] {
                    let _ = fs::remove_file(root.join(format!("{LEDGER}{suffix}")));
                }
                let (ledger, _) = Ledger::open(&ledger_file).map_err(ledger_error)?;
                (ledger, true)
            }
            Err(error) => return Err(ledger_error(error)),
        };
        if recreated {
            // Files a different ledger recorded would sit uncounted under no cap.
            let _ = fs::remove_dir_all(root.join("d"));
            let _ = fs::remove_dir_all(root.join("basemap"));
        }
        let bounds = regions
            .iter()
            .map(|region| Bounds {
                south: region.bounds.south,
                west: region.bounds.west,
                north: region.bounds.north,
                east: region.bounds.east,
            })
            .collect();
        let pointer_file = if cfg!(debug_assertions) {
            std::env::var_os("SCENIC_POINTER_FILE").map(PathBuf::from)
        } else {
            None
        };
        Ok(Arc::new(Self {
            root: root.to_owned(),
            transport,
            regions,
            bounds,
            ledger: Mutex::new(ledger),
            fetching: Mutex::new(HashMap::new()),
            touched: Mutex::new(HashMap::new()),
            clock,
            pointer_file,
            pointers_tried: Mutex::new(PointerTries::default()),
            feeds_tried: Mutex::new(PointerTries::default()),
            temp_count: AtomicU64::new(0),
            feeds_version: AtomicU64::new(0),
            units_version: AtomicU64::new(0),
            downloads: Mutex::new(Vec::new()),
            limits,
        }))
    }

    fn now(&self) -> i64 {
        (self.clock)()
    }

    fn lock(&self) -> MutexGuard<'_, Ledger> {
        self.ledger.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn temp_file(&self) -> PathBuf {
        let count = self.temp_count.fetch_add(1, Ordering::Relaxed);
        self.root.join("tmp").join(format!("{count}.part"))
    }

    /// Holds `key` while it is looked up and fetched, so a second reader waits for the first.
    fn hold<T>(&self, key: &str, work: impl FnOnce() -> T) -> T {
        let held = {
            let mut fetching = self.fetching.lock().unwrap_or_else(PoisonError::into_inner);
            Arc::clone(fetching.entry(key.to_owned()).or_default())
        };
        let result = {
            let _turn = held.lock().unwrap_or_else(PoisonError::into_inner);
            work()
        };
        let mut fetching = self.fetching.lock().unwrap_or_else(PoisonError::into_inner);
        // The map's reference and ours: nobody else is waiting.
        if Arc::strong_count(&held) == 2 {
            fetching.remove(key);
        }
        result
    }

    fn viewed_cap(&self, ledger: &Ledger) -> Option<u64> {
        let id = ledger
            .meta("cap")
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .unwrap_or_else(|| DEFAULT_COVERAGE.to_owned());
        policy::coverage_bytes(&id)
            .or_else(|| policy::coverage_bytes(DEFAULT_COVERAGE))
            .flatten()
            .map(|cap| cap / self.limits.scale)
    }

    fn cap(&self, ledger: &Ledger, class: StoreClass) -> Option<u64> {
        match class {
            StoreClass::Kept => Some(KEPT_CAP_BYTES / self.limits.scale),
            StoreClass::Viewed => self.viewed_cap(ledger),
        }
    }

    /// Deletes entries and their files; returns the files and bytes removed.
    fn forget(&self, ledger: &Ledger, keys: &[String]) -> (u32, u64) {
        let mut files = 0;
        let mut bytes = 0;
        let mut touched = self.touched.lock().unwrap_or_else(PoisonError::into_inner);
        for key in keys {
            touched.remove(key);
            let stored: Option<(i64, i64)> = ledger
                .connection
                .query_row(
                    "DELETE FROM entries WHERE key = ?1 RETURNING bytes, missing",
                    [key],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .ok()
                .flatten();
            if let Some((size, 0)) = stored {
                files += 1;
                bytes += size as u64;
                let file = self.root.join(key);
                let _ = fs::remove_file(&file);
                // Emptied folders go too, up to the hash folder; a folder still holding files stays.
                for folder in file.ancestors().skip(1) {
                    if folder.parent() == Some(self.root.as_path())
                        || fs::remove_dir(folder).is_err()
                    {
                        break;
                    }
                }
            }
        }
        (files, bytes)
    }

    /// Deletes the least recently used files of `class` once it is over `cap`, down to nine
    /// tenths of it, so a full cache sweeps once per tenth of its cap rather than on every write.
    fn evict(&self, ledger: &Ledger, class: StoreClass, cap: Option<u64>) {
        let Some(cap) = cap else {
            return;
        };
        let total = ledger.class_bytes(class);
        if total > cap {
            let pinned = ledger.pinned();
            let exempt: u64 = ledger
                .exempt_files(class, &pinned)
                .iter()
                .map(|(_, bytes)| bytes)
                .sum();
            let counted = total.saturating_sub(exempt);
            // Files eviction passes over may fill the cap alone; then there is nothing to sweep.
            if counted > cap {
                let target = cap - cap / 10;
                let oldest = ledger.oldest(class, counted.saturating_sub(target), |key| {
                    is_exempt(key, &pinned)
                });
                let stored: Vec<Stored> = oldest
                    .iter()
                    .map(|(key, bytes)| Stored {
                        key,
                        bytes: *bytes,
                        exempt: is_exempt(key, &pinned),
                    })
                    .collect();
                let doomed = policy::evictions(&stored, counted, target);
                self.forget(ledger, &doomed);
            }
        }
    }

    /// A stored copy of `key`: `Some(Some)` on disk, `Some(None)` a remembered 404, None absent.
    fn stored(&self, key: &str) -> Option<Option<Got>> {
        let ledger = self.lock();
        let entry = ledger.entry(key)?;
        let file = self.root.join(key);
        if entry.missing {
            Some(None)
        // A file shorter than recorded lost its tail to a power cut; it is fetched again.
        } else if fs::metadata(&file)
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() == entry.bytes)
        {
            self.touch(&ledger, key);
            Some(Some(Got {
                file: Some(file),
                bytes: None,
            }))
        } else {
            // Something outside the store deleted or cut it: forget the row and fetch again.
            self.forget(&ledger, &[key.to_owned()]);
            None
        }
    }

    fn touch(&self, ledger: &Ledger, key: &str) {
        let now = self.now();
        let mut touched = self.touched.lock().unwrap_or_else(PoisonError::into_inner);
        let last = touched.get(key).copied().unwrap_or(i64::MIN / 2);
        if now - last >= TOUCH_AFTER_MS {
            touched.insert(key.to_owned(), now);
            ledger.touch(key, now);
        }
    }

    /// Writes fetched bytes under `key` and records them; on a full disk, evicts the viewed class
    /// as if its cap were half (so to 45% of it) and retries once, else hands the bytes back
    /// unkept. None when no pointer names `key`'s hash any more.
    fn keep_bytes(&self, key: &str, path: Option<&str>, bytes: Vec<u8>) -> Option<Got> {
        let temp = self.temp_file();
        let mut written = fs::write(&temp, &bytes);
        if written
            .as_ref()
            .is_err_and(|error| error.kind() == ErrorKind::StorageFull)
        {
            let ledger = self.lock();
            let half = self.viewed_cap(&ledger).map_or(0, |cap| cap / 2);
            self.evict(&ledger, StoreClass::Viewed, Some(half));
            drop(ledger);
            written = fs::write(&temp, &bytes);
        }
        let placed = match written {
            Ok(()) => self.place(&temp, key, path, None),
            Err(error) => {
                let _ = fs::remove_file(&temp);
                Err(error)
            }
        };
        match placed {
            Ok(Placed::Kept(file)) => Some(Got {
                file: Some(file),
                bytes: Some(bytes),
            }),
            Ok(Placed::Stale) => None,
            Err(_) => Some(Got {
                file: None,
                bytes: Some(bytes),
            }),
        }
    }

    /// Moves a fetched file from `temp` into place under `key` and records it, pinning it for
    /// `region` while that region is downloaded, then evicts its class down to the cap. `temp` is
    /// deleted on an error, or when no pointer names the hash any more.
    fn place(
        &self,
        temp: &Path,
        key: &str,
        path: Option<&str>,
        region: Option<&str>,
    ) -> std::io::Result<Placed> {
        let now = self.now();
        // On the disk before it is renamed in, or a power cut can leave the name over a short file.
        let synced = fs::File::open(temp).and_then(|file| file.sync_all());
        let moved = synced
            .and_then(|()| fs::metadata(temp))
            .and_then(|metadata| {
                // Held through the rename, so no reader sees the row before its file lands.
                let ledger = self.lock();
                let hash = key
                    .strip_prefix("d/")
                    .and_then(|rest| rest.split_once('/'))
                    .map(|(hash, _)| hash);
                let stale = path
                    .zip(hash)
                    .is_some_and(|(path, hash)| !ledger.wanted(path, hash));
                if stale {
                    Ok(Placed::Stale)
                // The row goes in before the rename: a kill between leaves a row the next read
                // heals, never a file no row counts.
                } else if ledger.record(key, path, metadata.len(), false, now) {
                    let pinned =
                        region.filter(|region| ledger.meta(&format!("pin/{region}")).is_some());
                    if let (Some(region), Some(path)) = (pinned, path) {
                        let _ = ledger.connection.execute(
                            "INSERT OR IGNORE INTO pins (region, path) VALUES (?1, ?2)",
                            params![region, path],
                        );
                    }
                    let destination = self.root.join(key);
                    let placed = move_file(temp, &destination);
                    if placed.is_ok() {
                        self.touched
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .insert(key.to_owned(), now);
                        if let Some(path) = path {
                            self.drop_older_feeds(&ledger, key, path);
                        }
                        let class = path.map_or(StoreClass::Viewed, policy::store_class);
                        let cap = self.cap(&ledger, class);
                        self.evict(&ledger, class, cap);
                    } else {
                        self.forget(&ledger, &[key.to_owned()]);
                    }
                    placed.map(|()| Placed::Kept(destination))
                } else {
                    Err(std::io::Error::other("the ledger refused the entry"))
                }
            });
        if !matches!(moved, Ok(Placed::Kept(_))) {
            let _ = fs::remove_file(temp);
        }
        moved
    }

    /// Forgets a feed path's copies under other hashes once its current copy, `key`, is on disk;
    /// a timetable keeps its most recently used older copy until a router has read the new one
    /// ([`Store::settle_feed`]), so a copy that won't parse never leaves it with none.
    fn drop_older_feeds(&self, ledger: &Ledger, key: &str, path: &str) {
        let current = ledger
            .hash_of(path, ledger.units.as_ref())
            .is_some_and(|hash| key == format!("d/{hash}/{path}"));
        if policy::is_feed(path) && current {
            let mut older = Self::older_copies(ledger, key, path);
            if is_timetable(path) {
                let fallback = ledger
                    .files(None)
                    .into_iter()
                    .rev()
                    .map(|(stored, _, _)| stored)
                    .find(|stored| stored != key && path_of(stored) == Some(path));
                older.retain(|stored| Some(stored) != fallback.as_ref());
            }
            self.forget(ledger, &older);
        }
    }

    /// A feed path's copies under hashes other than `key`'s, 404 records included.
    fn older_copies(ledger: &Ledger, key: &str, path: &str) -> Vec<String> {
        ledger
            .data_keys()
            .into_iter()
            .map(|(stored, _)| stored)
            .filter(|stored| stored != key && path_of(stored) == Some(path))
            .collect()
    }

    /// Forgets a feed path's older copies once a reader has parsed the copy the pointer names.
    pub(crate) fn settle_feed(&self, path: &str) {
        let ledger = self.lock();
        if let Some(hash) = ledger.hash_of(path, ledger.units.as_ref()) {
            let key = format!("d/{hash}/{path}");
            if ledger.entry(&key).is_some_and(|entry| !entry.missing) {
                let older = Self::older_copies(&ledger, &key, path);
                self.forget(&ledger, &older);
            }
        }
    }

    /// Forgets the copy of a feed path the pointer names, which a reader could not parse, so the
    /// next read fetches it again; older copies stay to fall back on.
    pub(crate) fn discard_feed(&self, path: &str) {
        let ledger = self.lock();
        if let Some(hash) = ledger.hash_of(path, ledger.units.as_ref()) {
            self.forget(&ledger, &[format!("d/{hash}/{path}")]);
        }
    }

    fn fetch_url(
        &self,
        url: &str,
        path: &str,
        progress: Option<Arc<dyn ProgressListener>>,
    ) -> Result<Fetched, ScenicError> {
        if is_large(path) {
            let temp = self.temp_file();
            let cancel = DownloadCancel::new();
            let downloads = || {
                self.downloads
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
            };
            downloads().push((path.to_owned(), Arc::clone(&cancel)));
            let downloaded = self.transport.download(
                url.to_owned(),
                temp.display().to_string(),
                progress,
                Arc::clone(&cancel),
            );
            downloads().retain(|(_, held)| !Arc::ptr_eq(held, &cancel));
            let status = match downloaded {
                Ok(_) if cancel.is_cancelled() => Err(ScenicError::Cancelled),
                other => other,
            }
            .inspect_err(|_| {
                let _ = fs::remove_file(&temp);
            })?;
            if status == 200 {
                Ok(Fetched::File(temp))
            } else {
                let _ = fs::remove_file(&temp);
                Ok(Fetched::Status(status))
            }
        } else {
            let reply = self.transport.get(url.to_owned(), FULL_WAIT_MS)?;
            if reply.status == 200 {
                Ok(Fetched::Bytes(reply.body))
            } else {
                Ok(Fetched::Status(reply.status))
            }
        }
    }

    /// A data file under its hash: from disk, else fetched and kept.
    fn data_file(
        &self,
        path: &str,
        hash: &str,
        base: &str,
        progress: Option<Arc<dyn ProgressListener>>,
        retry_feed: bool,
    ) -> Result<Option<Got>, ScenicError> {
        let key = format!("d/{hash}/{path}");
        let lookup = self.hold(&key, || match self.stored(&key) {
            Some(Some(got)) => Ok(Lookup::Found(got)),
            Some(None) => Ok(Lookup::Missing { now: false }),
            None => self.fetch_data(&key, path, hash, base, progress.clone()),
        })?;
        match lookup {
            Lookup::Found(got) => {
                if policy::shade_key(path).is_some() {
                    self.keep_one_season(path);
                }
                Ok(Some(got))
            }
            // A feed's hash goes stale while the app stays open; the pointer names its successor.
            Lookup::Missing { now: true } if retry_feed && policy::is_feed(path) => {
                self.read_feed_pointer(NETWORK_WAIT_MS);
                let (fresh, base) = {
                    let ledger = self.lock();
                    (ledger.hash_of(path, ledger.units.as_ref()), ledger.base())
                };
                match fresh {
                    Some(fresh) if fresh != hash => {
                        self.data_file(path, &fresh, &base, progress, false)
                    }
                    _ => Ok(None),
                }
            }
            Lookup::Missing { .. } => Ok(None),
            // A new unit map came in while it was fetched.
            Lookup::Stale => self.read_data(path, progress),
        }
    }

    /// Fetches a data file absent from disk and keeps it.
    fn fetch_data(
        &self,
        key: &str,
        path: &str,
        hash: &str,
        base: &str,
        progress: Option<Arc<dyn ProgressListener>>,
    ) -> Result<Lookup, ScenicError> {
        match self.fetch_url(&format!("{base}{key}"), path, progress) {
            Ok(Fetched::Bytes(bytes)) => Ok(self
                .keep_bytes(key, Some(path), bytes)
                .map_or(Lookup::Stale, Lookup::Found)),
            Ok(Fetched::File(temp)) => match self.place(&temp, key, Some(path), None) {
                Ok(Placed::Kept(file)) => Ok(Lookup::Found(Got {
                    file: Some(file),
                    bytes: None,
                })),
                Ok(Placed::Stale) => Ok(Lookup::Stale),
                Err(error) => Err(read_error(&self.root.join(key), error)),
            },
            Ok(Fetched::Status(404)) => {
                self.lock().record(key, Some(path), 0, true, self.now());
                Ok(Lookup::Missing { now: true })
            }
            Ok(Fetched::Status(status)) => self
                .older_feed(path, hash)
                .map(Lookup::Found)
                .ok_or_else(|| ScenicError::Fetch {
                    path: path.to_owned(),
                    reason: format!("HTTP {status}"),
                }),
            Err(error) => self.older_feed(path, hash).map(Lookup::Found).ok_or(error),
        }
    }

    /// Another stored copy of a feed path, under any hash, for when its fetch failed.
    fn older_feed(&self, path: &str, hash: &str) -> Option<Got> {
        if !policy::is_feed(path) {
            return None;
        }
        let ledger = self.lock();
        let asked = format!("d/{hash}/{path}");
        ledger
            .files(Some(StoreClass::Kept))
            .into_iter()
            .rev()
            .map(|(key, _, _)| key)
            .find(|key| path_of(key) == Some(path) && *key != asked)
            .map(|key| self.root.join(key))
            .filter(|file| file.is_file())
            .map(|file| Got {
                file: Some(file),
                bytes: None,
            })
    }

    /// Reads the pointers while no unit map is stored, so a read has one; a reader arriving while
    /// that read runs waits for it, and after a failure the next try waits out a backoff.
    fn ensure_pointers(&self) {
        if self.lock().units.is_none() {
            let mut tries = self
                .pointers_tried
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let now = self.now();
            if tries.due(now) && self.lock().units.is_none() {
                self.refresh(now);
                tries.last_at = Some(now);
                if self.lock().units.is_none() {
                    tries.failures += 1;
                }
            }
        }
    }

    /// Reads the feed pointer while none is stored, as [`Store::ensure_pointers`] reads the unit
    /// map: readers wait for a read in flight, and a failure backs off.
    fn ensure_feed_pointer(&self) {
        let has_feeds = || self.lock().meta("feeds").is_some();
        if !has_feeds() {
            let mut tries = self
                .feeds_tried
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let now = self.now();
            if tries.due(now) && !has_feeds() {
                self.read_feed_pointer(FULL_WAIT_MS);
                tries.last_at = Some(now);
                if !has_feeds() {
                    tries.failures += 1;
                }
            }
        }
    }

    /// How many times a different feed pointer has been adopted since the store opened.
    pub(crate) fn feeds_version(&self) -> u64 {
        self.feeds_version.load(Ordering::SeqCst)
    }

    /// The error for a read that needs the unit map while none could be read.
    fn no_unit_map(path: &str) -> ScenicError {
        ScenicError::Fetch {
            path: path.to_owned(),
            reason: "the map's data index could not be read".to_owned(),
        }
    }

    fn read_data(
        &self,
        path: &str,
        progress: Option<Arc<dyn ProgressListener>>,
    ) -> Result<Option<Got>, ScenicError> {
        let feed = policy::is_feed(path);
        if feed {
            self.ensure_feed_pointer();
        }
        let (hash, base, has_units, has_feeds) = {
            let ledger = self.lock();
            (
                ledger.hash_of(path, ledger.units.as_ref()),
                ledger.base(),
                ledger.units.is_some(),
                ledger.meta("feeds").is_some(),
            )
        };
        match hash {
            Some(hash) => self.data_file(path, &hash, &base, progress, true),
            // Without the feed pointer a feed's absence is unknown, so it is not called missing.
            None if feed && !has_feeds => Err(ScenicError::Fetch {
                path: path.to_owned(),
                reason: "the feed pointer could not be read".to_owned(),
            }),
            None if has_units => Ok(None),
            None => Err(Self::no_unit_map(path)),
        }
    }

    /// The bin table a shade path's season is read from.
    fn season_table(path: &str, region: &str) -> String {
        if path.starts_with("routing/") {
            format!("routing/shade/{region}/bins.json")
        } else {
            format!("tiles/shade/{region}/buckets.json")
        }
    }

    /// Keeps one season of a region's shade: a stored bin of a new season deletes the others.
    fn keep_one_season(&self, path: &str) {
        let Some(key) = policy::shade_key(path) else {
            return;
        };
        let table_path = Self::season_table(path, &key.region);
        let Ok(Some(table)) = self
            .read_data(&table_path, None)
            .and_then(|got| got.map(Got::bytes).transpose())
        else {
            return;
        };
        let Some(season) = policy::bin_season(&table, key.bin) else {
            return;
        };
        let kept: HashSet<u32> = policy::season_bins(&table, season).into_iter().collect();
        let ledger = self.lock();
        let marker = format!("season/{}", key.region);
        if ledger.meta_number(&marker) == Some(i64::from(season)) {
            return;
        }
        ledger.set_meta(&marker, season.to_string().as_bytes());
        // A downloaded region's bins stay; the download list moves them on when the season does.
        let pinned = ledger.pinned();
        let doomed: Vec<String> = ledger
            .data_keys()
            .into_iter()
            .filter(|(stored, _)| {
                path_of(stored).is_some_and(|path| {
                    !pinned.contains(path)
                        && policy::shade_key(path).is_some_and(|other| {
                            other.region == key.region && !kept.contains(&other.bin)
                        })
                })
            })
            .map(|(stored, _)| stored)
            .collect();
        self.forget(&ledger, &doomed);
    }

    fn read_unit_map(&self, has_copy: bool) -> Option<Vec<u8>> {
        if let Some(file) = &self.pointer_file {
            return fs::read(file).ok();
        }
        let wait = if has_copy {
            NETWORK_WAIT_MS
        } else {
            FULL_WAIT_MS
        };
        for url in data_index_urls() {
            match self.transport.get(url, wait) {
                Ok(reply) if reply.status == 200 => return Some(reply.body),
                Ok(_) => {}
                Err(_) => return None,
            }
        }
        None
    }

    /// Reads the feed pointer from the network and adopts it, returning the files and bytes it
    /// swept; None when the network did not answer.
    fn read_feed_pointer(&self, wait: u32) -> Option<(u32, u64)> {
        let url = format!("{}{FEED_POINTER}", self.lock().base());
        let body = match self.transport.get(url, wait) {
            Ok(reply) if reply.status == 200 => reply.body,
            _ => return None,
        };
        let pointer = FeedPointer::parse(&body).ok()?;
        let now = self.now();
        let mut ledger = self.lock();
        ledger.set_meta("feeds_at", now.to_string().as_bytes());
        if ledger.meta("feeds").as_deref() == Some(body.as_slice()) {
            Some((0, 0))
        } else {
            ledger.set_meta("feeds", &body);
            let stored = ledger.data_keys();
            let stored_pairs: Vec<(&str, &str)> = stored
                .iter()
                .filter_map(|(key, hash)| Some((path_of(key)?, hash.as_str())))
                .collect();
            let pinned = ledger.pinned();
            let doomed: Vec<String> = policy::stale_feeds(&stored_pairs, &pointer)
                .into_iter()
                .filter(|(path, _)| {
                    // A downloaded region keeps its old copy until the new one is on disk, and so
                    // does a timetable anywhere, which plans on while its successor can't be read.
                    let replaced = pointer.hash(&unit_of(path)).is_some_and(|fresh| {
                        ledger
                            .entry(&format!("d/{fresh}/{path}"))
                            .is_some_and(|entry| !entry.missing)
                    });
                    !(pinned.contains(*path) || is_timetable(path)) || replaced
                })
                .map(|(path, hash)| format!("d/{hash}/{path}"))
                .collect();
            ledger.feeds = pointer;
            self.feeds_version.fetch_add(1, Ordering::SeqCst);
            Some(self.forget(&ledger, &doomed))
        }
    }

    /// Switches to a unit map and deletes what it makes outdated.
    fn adopt_units(
        &self,
        ledger: &mut Ledger,
        bytes: &[u8],
        units: scenic_core::DataIndex,
    ) -> (u32, u64) {
        ledger.set_meta("pointer", bytes);
        ledger.delete_meta("pending_pointer");
        ledger.pending = None;
        let doomed: Vec<String> = ledger
            .data_keys()
            .into_iter()
            .filter(|(key, hash)| {
                path_of(key).is_some_and(|path| policy::outdated(path, hash, &units))
            })
            .map(|(key, _)| key)
            .collect();
        ledger.units = Some(units);
        self.units_version.fetch_add(1, Ordering::SeqCst);
        self.forget(ledger, &doomed)
    }

    /// Takes a unit map the network gave: adopted at once with no region downloaded, else waiting,
    /// however long, until every downloaded region is whole under it.
    fn take_unit_map(&self, bytes: &[u8], now: i64) -> (u32, u64) {
        let Ok(units) = scenic_core::DataIndex::parse(bytes) else {
            return (0, 0);
        };
        let mut ledger = self.lock();
        ledger.set_meta("pointer_at", now.to_string().as_bytes());
        if ledger.meta("pointer").as_deref() == Some(bytes) {
            ledger.delete_meta("pending_pointer");
            ledger.pending = None;
            self.sweep_passed_over(&ledger)
        } else if ledger.units.is_none() || ledger.pinned_regions().is_empty() {
            self.adopt_units(&mut ledger, bytes, units)
        } else {
            ledger.set_meta("pending_pointer", bytes);
            ledger.pending = Some(units);
            self.sweep_passed_over(&ledger)
        }
    }

    /// Deletes files fetched for a waiting unit map that a later one replaced, which neither the
    /// map in force nor the waiting one names.
    fn sweep_passed_over(&self, ledger: &Ledger) -> (u32, u64) {
        let maps: Vec<&scenic_core::DataIndex> =
            ledger.units.iter().chain(&ledger.pending).collect();
        let doomed: Vec<String> = ledger
            .data_keys()
            .into_iter()
            .filter(|(key, hash)| {
                path_of(key).is_some_and(|path| {
                    maps.iter().all(|units| policy::outdated(path, hash, units))
                })
            })
            .map(|(key, _)| key)
            .collect();
        self.forget(ledger, &doomed)
    }

    /// Every path of a region's download with the hash it is wanted under: the pending unit map's
    /// when one waits.
    fn region_files(&self, region: &str, now: i64) -> Result<Vec<(String, String)>, ScenicError> {
        let info = self
            .regions
            .iter()
            .find(|info| info.id == region)
            .ok_or_else(|| ScenicError::Decode {
                reason: format!("no region {region}"),
            })?;
        let (units, base) = {
            let ledger = self.lock();
            (
                ledger.pending.clone().or_else(|| ledger.units.clone()),
                ledger.base(),
            )
        };
        let hash_of = |path: &str| self.lock().hash_of(path, units.as_ref());
        let table = format!("routing/shade/{region}/bins.json");
        let season_bins = hash_of(&table)
            .and_then(|hash| {
                self.data_file(&table, &hash, &base, None, false)
                    .ok()
                    .flatten()
            })
            .and_then(|got| got.bytes().ok())
            .map(|bytes| policy::season_bins(&bytes, policy::season_at(now)))
            .unwrap_or_default();
        let has_sheds = info.overlays.iter().any(|layer| layer == "scaffolding");
        Ok(
            policy::download_list(region, &info.overlays, has_sheds, &season_bins)
                .into_iter()
                .filter_map(|path| hash_of(&path).map(|hash| (path, hash)))
                .collect(),
        )
    }

    /// The region's files not yet on disk; for a downloaded region, pins the whole list first,
    /// keeping the pins of the files in force while a unit map waits.
    fn missing_items(&self, region: &str, now: i64) -> Result<Vec<DownloadItem>, ScenicError> {
        let files = self.region_files(region, now)?;
        let ledger = self.lock();
        if ledger.meta(&format!("pin/{region}")).is_some() {
            if ledger.pending.is_none() {
                let _ = ledger
                    .connection
                    .execute("DELETE FROM pins WHERE region = ?1", [region]);
            }
            for (path, _) in &files {
                let _ = ledger.connection.execute(
                    "INSERT OR IGNORE INTO pins (region, path) VALUES (?1, ?2)",
                    params![region, path],
                );
            }
        }
        let base = ledger
            .pending
            .as_ref()
            .or(ledger.units.as_ref())
            .map_or_else(|| DATA_HOST.to_owned(), |units| units.base.clone());
        Ok(files
            .into_iter()
            .filter_map(|(path, hash)| {
                let key = format!("d/{hash}/{path}");
                let on_disk = ledger.entry(&key).is_some_and(|entry| !entry.missing)
                    && self.root.join(&key).is_file();
                (!on_disk).then(|| DownloadItem {
                    url: format!("{base}{key}"),
                    path,
                    hash,
                })
            })
            .collect())
    }

    fn pin_record(ledger: &Ledger, region: &str) -> Option<serde_json::Value> {
        serde_json::from_slice(&ledger.meta(&format!("pin/{region}"))?).ok()
    }

    /// Recomputes whether a downloaded region is complete and how many bytes it holds.
    fn update_region(&self, region: &str, now: i64) -> bool {
        let complete = self
            .missing_items(region, now)
            .is_ok_and(|missing| missing.is_empty());
        let ledger = self.lock();
        let Some(mut record) = Self::pin_record(&ledger, region) else {
            return complete;
        };
        let paths: HashSet<String> = ledger
            .strings("SELECT path FROM pins WHERE region = ?1", region)
            .into_iter()
            .collect();
        let bytes: u64 = ledger
            .files(None)
            .iter()
            .filter(|(key, _, _)| path_of(key).is_some_and(|path| paths.contains(path)))
            .map(|(_, _, bytes)| bytes)
            .sum();
        record["complete"] = json!(complete);
        record["bytes"] = json!(bytes);
        ledger.set_meta(&format!("pin/{region}"), record.to_string().as_bytes());
        complete
    }
}

#[uniffi::export]
impl Store {
    /// Opens (or creates) the store under `root`, emptying `tmp/`.
    ///
    /// `regions` are the app's regions: the basemap is kept over their bounds, and
    /// [`Store::download_list`] lists their layers. A debug build reads the unit map from the file
    /// the environment variable `SCENIC_POINTER_FILE` names, when set, instead of the network.
    #[uniffi::constructor]
    pub fn open(
        root: String,
        transport: Arc<dyn Transport>,
        regions: Vec<RegionInfo>,
    ) -> Result<Arc<Self>, ScenicError> {
        Self::open_with(
            Path::new(&root),
            transport,
            regions,
            Box::new(system_now),
            Limits { scale: 1 },
        )
    }

    /// Re-reads the pointers when an hour has passed, adopts what changed and sweeps; safe to call often.
    pub fn refresh(&self, now_ms: i64) -> StoreStatus {
        let mut status = StoreStatus::default();
        let (units_due, feeds_due, has_units, has_feeds) = {
            let ledger = self.lock();
            let due = |key: &str| {
                ledger
                    .meta_number(key)
                    .is_none_or(|at| now_ms - at >= POINTER_EVERY_MS)
            };
            (
                self.pointer_file.is_some() || due("pointer_at"),
                due("feeds_at"),
                ledger.units.is_some(),
                ledger.meta("feeds").is_some(),
            )
        };
        let mut tried = false;
        let mut reached = false;
        let mut sweep = |(files, bytes): (u32, u64)| {
            status.swept_files += files;
            status.swept_bytes += bytes;
        };
        if units_due {
            tried = true;
            if let Some(bytes) = self.read_unit_map(has_units) {
                reached = true;
                sweep(self.take_unit_map(&bytes, now_ms));
                if self.pointer_file.is_none() {
                    let newer = format!("{DATA_HOST}live/data-{}.json", DATA_GENERATION + 1);
                    // Only a definite answer moves the flag; a stall leaves it as it was.
                    let found = match self.transport.get(newer, NETWORK_WAIT_MS) {
                        Ok(reply) if reply.status == 200 => Some(b"1"),
                        Ok(reply) if reply.status == 404 => Some(b"0"),
                        _ => None,
                    };
                    if let Some(found) = found {
                        self.lock().set_meta("newer_generation", found);
                    }
                }
            }
        }
        if feeds_due {
            tried = true;
            let wait = if has_feeds {
                NETWORK_WAIT_MS
            } else {
                FULL_WAIT_MS
            };
            if let Some(swept) = self.read_feed_pointer(wait) {
                reached = true;
                sweep(swept);
            }
        }
        status.offline = tried && !reached;
        let regions = {
            let ledger = self.lock();
            status.newer_generation = ledger.meta("newer_generation").as_deref() == Some(b"1");
            ledger.pinned_regions()
        };
        status.regions_to_update = regions
            .into_iter()
            .filter(|region| !self.update_region(region, now_ms))
            .collect();
        // Downloads already whole under a waiting map start no job to switch to it, so switch here.
        if status.regions_to_update.is_empty() && self.lock().pending.is_some() {
            let (files, bytes) = self.switch_to_pending();
            status.swept_files += files;
            status.swept_bytes += bytes;
        }
        status
    }

    /// A data file's bytes; None where the deploy has no such file.
    pub fn read(&self, path: String) -> Result<Option<Vec<u8>>, ScenicError> {
        self.ensure_pointers();
        self.read_data(&path, None)?.map(Got::bytes).transpose()
    }

    /// A data file's absolute path on disk, fetched first if absent; None as for `read`.
    pub fn file(
        &self,
        path: String,
        progress: Option<Arc<dyn ProgressListener>>,
    ) -> Result<Option<String>, ScenicError> {
        self.ensure_pointers();
        match self.read_data(&path, progress)? {
            Some(Got {
                file: Some(file), ..
            }) => Ok(Some(file.display().to_string())),
            Some(_) => Err(ScenicError::Read {
                path,
                reason: "no room on the device to keep it".to_owned(),
            }),
            None => Ok(None),
        }
    }

    /// Whether a data file is on disk now, without fetching.
    pub fn has(&self, path: String) -> bool {
        let ledger = self.lock();
        ledger
            .hash_of(&path, ledger.units.as_ref())
            .map(|hash| format!("d/{hash}/{path}"))
            .is_some_and(|key| {
                ledger.entry(&key).is_some_and(|entry| !entry.missing)
                    && self.root.join(&key).is_file()
            })
    }

    /// A Protomaps tile, from the store or the network; other URLs on that host pass straight through.
    pub fn basemap_tile(&self, url: String) -> Result<HttpReply, ScenicError> {
        let Some(key) = policy::basemap_key(&url, &self.bounds) else {
            return self.transport.get(url, FULL_WAIT_MS);
        };
        self.hold(&key, || {
            if let Some(Some(got)) = self.stored(&key) {
                Ok(HttpReply {
                    status: 200,
                    body: got.bytes()?,
                })
            } else {
                let reply = self.transport.get(url, FULL_WAIT_MS)?;
                if reply.status == 200 {
                    self.keep_bytes(&key, None, reply.body.clone());
                }
                Ok(reply)
            }
        })
    }

    /// Stops the downloads in flight of `region`'s data files, such as its graph when the app
    /// leaves the region; the reads waiting on them fail with [`ScenicError::Cancelled`].
    pub fn cancel_downloads(&self, region: String) {
        let doomed: Vec<Arc<DownloadCancel>> = self
            .downloads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(path, _)| path.split(['/', '.', '-']).any(|part| part == region))
            .map(|(_, cancel)| Arc::clone(cancel))
            .collect();
        for cancel in doomed {
            cancel.cancel();
        }
    }

    /// The bytes on disk, by what holds them there.
    pub fn usage(&self) -> StoreUsage {
        self.lock().usage()
    }

    /// The viewed class's size as the settings line shows it ("340 MB kept" is the app's to assemble).
    pub fn usage_text(&self) -> Option<String> {
        policy::format_bytes(self.usage().viewed_bytes)
    }

    /// The coverage setting in force: `recent`, `city`, `both` or `unlimited`.
    pub fn coverage(&self) -> String {
        self.lock()
            .meta("cap")
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .filter(|id| policy::coverage_bytes(id).is_some())
            .unwrap_or_else(|| DEFAULT_COVERAGE.to_owned())
    }

    /// Saves the cap and evicts down to it at once.
    pub fn set_coverage(&self, id: String) -> Result<(), ScenicError> {
        if policy::coverage_bytes(&id).is_none() {
            return Err(ScenicError::Decode {
                reason: format!("no coverage {id}"),
            });
        }
        let ledger = self.lock();
        ledger.set_meta("cap", id.as_bytes());
        let cap = self.viewed_cap(&ledger);
        self.evict(&ledger, StoreClass::Viewed, cap);
        Ok(())
    }

    /// Deletes every viewed entry that is not pinned, the basemap included, and the season markers.
    pub fn clear_viewed(&self) {
        let ledger = self.lock();
        let pinned = ledger.pinned();
        let doomed: Vec<String> = ledger
            .files(Some(StoreClass::Viewed))
            .into_iter()
            .filter(|(key, _, _)| !path_of(key).is_some_and(|path| pinned.contains(path)))
            .map(|(key, _, _)| key)
            .collect();
        self.forget(&ledger, &doomed);
        for marker in ledger.meta_keys("season/") {
            ledger.delete_meta(&marker);
        }
    }

    /// What "Download this region" still has to fetch, under the pending unit map when one waits.
    pub fn download_list(
        &self,
        region: String,
        now_ms: i64,
    ) -> Result<Vec<DownloadItem>, ScenicError> {
        self.ensure_pointers();
        if self.lock().units.is_some() {
            self.missing_items(&region, now_ms)
        } else {
            Err(Self::no_unit_map(&region))
        }
    }

    /// The summed HEAD sizes of a region's whole download, or None offline.
    pub fn download_size(&self, region: String, now_ms: i64) -> Option<u64> {
        let base = {
            let ledger = self.lock();
            ledger
                .pending
                .as_ref()
                .or(ledger.units.as_ref())
                .map(|units| units.base.clone())?
        };
        self.region_files(&region, now_ms)
            .ok()?
            .into_iter()
            .map(|(path, hash)| self.transport.size(format!("{base}d/{hash}/{path}")))
            .sum()
    }

    /// Takes a finished download: moves `file` into place, records it and, while `region` is
    /// downloaded, pins it for `region`. A file whose hash no pointer names any more is deleted.
    pub fn adopt(
        &self,
        region: String,
        item: DownloadItem,
        file: String,
    ) -> Result<(), ScenicError> {
        let key = format!("d/{}/{}", item.hash, item.path);
        let placed = self
            .place(Path::new(&file), &key, Some(&item.path), Some(&region))
            .map_err(|error| read_error(&self.root.join(&key), error))?;
        if let Placed::Kept(_) = placed {
            self.keep_one_season(&item.path);
            self.update_region(&region, self.now());
        }
        Ok(())
    }

    /// Marks a region downloaded (or waiting) with its network choice; call before starting the job.
    pub fn pin_region(&self, region: String, wifi_only: bool) {
        let now = self.now();
        {
            let ledger = self.lock();
            let mut record = Self::pin_record(&ledger, &region)
                .unwrap_or_else(|| json!({"complete": false, "bytes": 0}));
            record["wifi_only"] = json!(wifi_only);
            record["at"] = json!(now);
            ledger.set_meta(&format!("pin/{region}"), record.to_string().as_bytes());
        }
        self.update_region(&region, now);
    }

    /// Forgets a region's download; its files fall back under the caps.
    pub fn unpin_region(&self, region: String) {
        let ledger = self.lock();
        ledger.delete_meta(&format!("pin/{region}"));
        let _ = ledger
            .connection
            .execute("DELETE FROM pins WHERE region = ?1", [&region]);
    }

    /// The downloaded regions.
    pub fn downloads(&self) -> Vec<RegionDownload> {
        let ledger = self.lock();
        ledger
            .pinned_regions()
            .into_iter()
            .filter_map(|region| {
                let record = Self::pin_record(&ledger, &region)?;
                Some(RegionDownload {
                    complete: record["complete"].as_bool().unwrap_or(false),
                    bytes: record["bytes"].as_u64().unwrap_or(0),
                    wifi_only: record["wifi_only"].as_bool().unwrap_or(true),
                    region,
                })
            })
            .collect()
    }

    /// Adopts a waiting unit map once every pinned region is complete under it, and sweeps.
    pub fn adopt_pending(&self) -> StoreStatus {
        let now = self.now();
        let mut status = StoreStatus::default();
        let regions = self.lock().pinned_regions();
        let incomplete: Vec<String> = regions
            .into_iter()
            .filter(|region| {
                !self
                    .missing_items(region, now)
                    .is_ok_and(|missing| missing.is_empty())
            })
            .collect();
        if incomplete.is_empty() {
            let (files, bytes) = self.switch_to_pending();
            status.swept_files = files;
            status.swept_bytes = bytes;
        }
        status.regions_to_update = incomplete;
        status.newer_generation = self.lock().meta("newer_generation").as_deref() == Some(b"1");
        status
    }
}

impl Store {
    /// Puts the waiting unit map in force, whatever is on disk, and sweeps.
    fn switch_to_pending(&self) -> (u32, u64) {
        let mut ledger = self.lock();
        let (Some(bytes), Some(units)) = (ledger.meta("pending_pointer"), ledger.pending.clone())
        else {
            return (0, 0);
        };
        self.adopt_units(&mut ledger, &bytes, units)
    }
}

impl DataFiles for Store {
    fn read(&self, path: String) -> Result<Option<Vec<u8>>, ScenicError> {
        Store::read(self, path)
    }
}

#[uniffi::export]
impl Overlays {
    /// The overlays over a store.
    #[uniffi::constructor(name = "over_store")]
    pub fn over_store(store: Arc<Store>, regions: Vec<RegionInfo>, manifest: Vec<u8>) -> Self {
        let mut overlays = Self::new(Arc::clone(&store) as Arc<dyn DataFiles>, regions, manifest);
        overlays.data_versions = Box::new(move || DataVersions {
            units: store.units_version.load(Ordering::SeqCst),
            feeds: store.feeds_version(),
        });
        overlays
    }
}

#[cfg(test)]
pub(crate) mod tests;
