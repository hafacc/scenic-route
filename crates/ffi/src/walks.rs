//! The streets this device has walked: location fixes queued in one SQLite file, matched onto the
//! region's graph when it is on the phone, and kept as the web keeps them, per region and street.
//!
//! Nothing here leaves the device: [`Walks`] has no transport.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, ErrorCode, params};
use scenic_core::{
    Graph, SnapIndex, WALK_KEEP_MS, WalkMatcher, WalkRecord, familiar_byte, record_walk,
};

use crate::error::ScenicError;
use crate::overlays::{Overlays, RegionInfo};
use crate::store::Store;

// A fix whose region's streets are not on the phone waits this long for them, then is deleted.
const QUEUE_KEEP_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const SCHEMA_VERSION: i64 = 1;

/// One location fix as the device reports it.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct WalkFix {
    /// Degrees north.
    pub lat: f64,
    /// Degrees east.
    pub lng: f64,
    /// Horizontal accuracy in meters.
    pub accuracy: f64,
    /// Meters per second, where the device reports it.
    pub speed: Option<f64>,
    /// When the fix was taken, in milliseconds since the epoch.
    pub at_ms: i64,
}

/// What one [`Walks::settle`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, uniffi::Record)]
pub struct WalkSettle {
    /// Street sightings counted.
    pub counted: u32,
    /// Fixes still queued, waiting for their region's streets.
    pub waiting: u32,
}

/// Told when the remembered streets change.
#[uniffi::export(with_foreign)]
pub trait WalksListener: Send + Sync {
    /// The streets changed: counted, faded or forgotten. Called on the thread that changed them.
    fn changed(&self);
}

// One region's matcher, kept for the graph it was built on.
struct RegionMatcher {
    graph: Arc<Graph>,
    index: SnapIndex,
    matcher: WalkMatcher,
}

// A queued fix and its row id.
type Queued = (i64, scenic_core::WalkFix);

struct Db {
    connection: Connection,
    // The newest fix ever queued in this process, so a fix handed in twice is queued once.
    last_at: Option<i64>,
}

/// This device's walks: a queue of unmatched fixes and the streets they counted, in one SQLite
/// file.
///
/// [`Walks::log`] only appends, so it is safe in a background wake-up; [`Walks::settle`] matches
/// the queue onto each region's graph. The matchers live in memory, as the web's live in its page,
/// so a walk split across two launches starts afresh in the second. Calls may come from any
/// thread.
#[derive(uniffi::Object)]
pub struct Walks {
    path: PathBuf,
    regions: Vec<RegionInfo>,
    db: Mutex<Db>,
    matchers: Mutex<HashMap<String, RegionMatcher>>,
    // Held through a settle, so two never interleave.
    settling: Mutex<()>,
    version: AtomicU64,
    // Bumped by forget, so a settle that began before it writes nothing.
    forgotten: AtomicU64,
    listeners: Mutex<Vec<Arc<dyn WalksListener>>>,
}

impl std::fmt::Debug for Walks {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Walks")
            .field("path", &self.path)
            .field("version", &self.version())
            .finish()
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Milliseconds since the epoch on the system clock.
pub(crate) fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_millis() as f64)
}

fn inside(region: &RegionInfo, lat: f64, lng: f64) -> bool {
    let bounds = region.bounds;
    (bounds.south..=bounds.north).contains(&lat) && (bounds.west..=bounds.east).contains(&lng)
}

fn open_connection(path: &Path) -> rusqlite::Result<Connection> {
    let connection = Connection::open(path)?;
    // A rollback journal, unlinked after each commit: a write-ahead log keeps old page images,
    // matched fixes among them, until it is cut.
    connection.pragma_update(None, "journal_mode", "DELETE")?;
    // A deleted fix is zeroed in the file, not just unlinked.
    connection.pragma_update(None, "secure_delete", "ON")?;
    let check: String = connection.pragma_query_value(None, "quick_check", |row| row.get(0))?;
    if check != "ok" {
        return Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
            Some(check),
        ));
    }
    let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version != SCHEMA_VERSION {
        connection.execute_batch(&format!(
            "DROP TABLE IF EXISTS fixes; DROP TABLE IF EXISTS streets; \
             CREATE TABLE fixes (id INTEGER PRIMARY KEY, region TEXT NOT NULL, \
               at INTEGER NOT NULL, lat REAL NOT NULL, lng REAL NOT NULL, \
               accuracy REAL NOT NULL, speed REAL); \
             CREATE INDEX fixes_by_region ON fixes (region, at); \
             CREATE TABLE streets (region TEXT NOT NULL, key INTEGER NOT NULL, \
               weight REAL NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (region, key)); \
             PRAGMA user_version = {SCHEMA_VERSION};"
        ))?;
    }
    Ok(connection)
}

// Whether the file itself is unreadable, as opposed to out of reach for now (locked before the
// first unlock, or no room).
fn corrupt(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
    )
}

// Deletes queued fixes over seven days older than `now_ms`.
fn drop_stale_fixes(connection: &Connection, now_ms: i64) -> rusqlite::Result<usize> {
    connection.execute(
        "DELETE FROM fixes WHERE at < ?1",
        [now_ms.saturating_sub(QUEUE_KEEP_MS)],
    )
}

// The owner's six-month rule: a street not walked again in that time is let go.
fn drop_faded_streets(connection: &Connection, now_ms: i64) -> rusqlite::Result<usize> {
    connection.execute(
        "DELETE FROM streets WHERE at < ?1",
        [now_ms as f64 - WALK_KEEP_MS],
    )
}

impl Walks {
    fn failed(&self, error: &rusqlite::Error) -> ScenicError {
        ScenicError::Read {
            path: self.path.display().to_string(),
            reason: error.to_string(),
        }
    }

    // A failed write costs the memory of this walk, not the session, as on the web.
    fn report(&self, error: &rusqlite::Error) {
        eprintln!("walks {}: {error}", self.path.display());
    }

    /// A region's remembered streets by durable key.
    pub(crate) fn records(&self, region: &str) -> HashMap<u64, WalkRecord> {
        self.try_records(region).unwrap_or_else(|error| {
            self.report(&error);
            HashMap::new()
        })
    }

    fn try_records(&self, region: &str) -> rusqlite::Result<HashMap<u64, WalkRecord>> {
        let db = locked(&self.db);
        let mut statement = db
            .connection
            .prepare_cached("SELECT key, weight, at FROM streets WHERE region = ?1")?;
        let rows = statement.query_map([region], |row| {
            Ok((
                row.get::<_, i64>(0)? as u64,
                WalkRecord {
                    weight: row.get(1)?,
                    at: row.get::<_, i64>(2)? as f64,
                },
            ))
        })?;
        rows.collect()
    }

    fn changed(&self) {
        self.version.fetch_add(1, Ordering::SeqCst);
        let listeners = locked(&self.listeners).clone();
        for listener in listeners {
            listener.changed();
        }
    }

    // The graph to match a region's fixes on: on the phone already, or fetched when it is the
    // region on screen.
    fn graph_for(
        store: &Store,
        overlays: &Overlays,
        region: &str,
        shown: Option<&str>,
    ) -> Option<Arc<Graph>> {
        if shown != Some(region) && !store.has(format!("routing/{region}.bin")) {
            return None;
        }
        overlays.graph(region).ok().flatten()
    }

    // The queued fixes of `region`, in time order.
    fn queued(&self, region: &str) -> rusqlite::Result<Vec<Queued>> {
        let db = locked(&self.db);
        let mut statement = db.connection.prepare_cached(
            "SELECT id, at, lat, lng, accuracy, speed FROM fixes WHERE region = ?1 \
             ORDER BY at, id",
        )?;
        statement
            .query_map([region], |row| {
                Ok((
                    row.get(0)?,
                    scenic_core::WalkFix {
                        at: row.get::<_, i64>(1)? as f64,
                        lat: row.get(2)?,
                        lng: row.get(3)?,
                        accuracy: row.get(4)?,
                        speed: row.get(5)?,
                    },
                ))
            })?
            .collect()
    }

    // `fixes` through a copy of the region's matcher: each street sighting as (durable key,
    // epoch ms), and the copy, which replaces the kept matcher only once the sightings are written.
    fn match_region(
        &self,
        region: &str,
        graph: Arc<Graph>,
        fixes: &[Queued],
    ) -> (Vec<(u64, f64)>, WalkMatcher) {
        let mut matchers = locked(&self.matchers);
        let kept = matchers
            .get(region)
            .is_some_and(|kept| Arc::ptr_eq(&kept.graph, &graph));
        if !kept {
            // Another graph numbers its edges anew, so the old one's passes mean nothing.
            matchers.insert(
                region.to_owned(),
                RegionMatcher {
                    index: SnapIndex::build(&graph),
                    graph,
                    matcher: WalkMatcher::default(),
                },
            );
        }
        let RegionMatcher {
            graph,
            index,
            matcher,
        } = matchers.get(region).expect("a matcher");
        let mut trial = matcher.clone();
        let mut sightings = Vec::new();
        for (_, fix) in fixes {
            sightings.extend(
                trial
                    .observe(fix, graph, index)
                    .into_iter()
                    .map(|key| (key, fix.at)),
            );
        }
        (sightings, trial)
    }

    // Counts `sightings` into the region's streets and drops the consumed fixes, in one
    // transaction: whether a street changed, or None when a forget came since `epoch` and nothing
    // was written.
    fn write_region(
        &self,
        region: &str,
        sightings: &[(u64, f64)],
        last_id: i64,
        epoch: u64,
    ) -> rusqlite::Result<Option<bool>> {
        let mut records = if sightings.is_empty() {
            HashMap::new()
        } else {
            self.try_records(region)?
        };
        for &(key, at) in sightings {
            record_walk(&mut records, key, at);
        }
        let mut db = locked(&self.db);
        if self.forgotten.load(Ordering::SeqCst) != epoch {
            return Ok(None);
        }
        let transaction = db.connection.transaction()?;
        if !sightings.is_empty() {
            transaction.execute("DELETE FROM streets WHERE region = ?1", [region])?;
            let mut insert = transaction.prepare_cached(
                "INSERT INTO streets (region, key, weight, at) VALUES (?1, ?2, ?3, ?4)",
            )?;
            for (key, record) in &records {
                insert.execute(params![
                    region,
                    *key as i64,
                    record.weight,
                    record.at as i64
                ])?;
            }
        }
        transaction.execute(
            "DELETE FROM fixes WHERE region = ?1 AND id <= ?2",
            params![region, last_id],
        )?;
        transaction.commit()?;
        Ok(Some(!sightings.is_empty()))
    }

    fn try_settle(
        &self,
        store: &Store,
        overlays: &Overlays,
        shown: Option<&str>,
        now_ms: i64,
    ) -> rusqlite::Result<(WalkSettle, bool)> {
        let epoch = self.forgotten.load(Ordering::SeqCst);
        let regions: Vec<String> = {
            let db = locked(&self.db);
            drop_stale_fixes(&db.connection, now_ms)?;
            let mut statement = db
                .connection
                .prepare_cached("SELECT DISTINCT region FROM fixes ORDER BY region")?;
            statement
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut settled = WalkSettle::default();
        let mut changed = false;
        for region in regions {
            let fixes = self.queued(&region)?;
            let Some(&(last_id, _)) = fixes.iter().max_by_key(|(id, _)| *id) else {
                continue;
            };
            let Some(graph) = Self::graph_for(store, overlays, &region, shown) else {
                continue;
            };
            let (sightings, matcher) = self.match_region(&region, Arc::clone(&graph), &fixes);
            if self.forgotten.load(Ordering::SeqCst) != epoch {
                break;
            }
            // A failed write keeps the old matcher, so the fixes still queued count again.
            let Some(wrote) = self.write_region(&region, &sightings, last_id, epoch)? else {
                break;
            };
            if let Some(kept) = locked(&self.matchers).get_mut(&region)
                && Arc::ptr_eq(&kept.graph, &graph)
            {
                kept.matcher = matcher;
            }
            changed |= wrote;
            settled.counted += sightings.len() as u32;
        }
        if self.forgotten.load(Ordering::SeqCst) != epoch {
            // A walk matched before the forget must not carry on into the next settle.
            locked(&self.matchers).clear();
        }
        let db = locked(&self.db);
        let faded = drop_faded_streets(&db.connection, now_ms)?;
        settled.waiting = db
            .connection
            .query_row("SELECT COUNT(*) FROM fixes", [], |row| row.get(0))?;
        Ok((settled, changed || faded > 0))
    }

    fn try_log(&self, fixes: &[WalkFix]) -> rusqlite::Result<()> {
        let mut guard = locked(&self.db);
        let db = &mut *guard;
        let transaction = db.connection.transaction()?;
        {
            let mut insert = transaction.prepare_cached(
                "INSERT INTO fixes (region, at, lat, lng, accuracy, speed) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for fix in fixes {
                // Two sources may hand in the same fix.
                if db.last_at.is_some_and(|last| fix.at_ms <= last) {
                    continue;
                }
                let Some(region) = self
                    .regions
                    .iter()
                    .find(|region| inside(region, fix.lat, fix.lng))
                else {
                    continue;
                };
                insert.execute(params![
                    region.id,
                    fix.at_ms,
                    fix.lat,
                    fix.lng,
                    fix.accuracy,
                    fix.speed
                ])?;
                db.last_at = Some(fix.at_ms);
            }
        }
        if let Some(newest) = db.last_at {
            drop_stale_fixes(&transaction, newest)?;
        }
        transaction.commit()
    }

    // Both deletes by age; whether a street went.
    fn try_prune(&self, now_ms: i64) -> rusqlite::Result<bool> {
        let db = locked(&self.db);
        drop_stale_fixes(&db.connection, now_ms)?;
        Ok(drop_faded_streets(&db.connection, now_ms)? > 0)
    }

    fn try_forget(&self) -> rusqlite::Result<()> {
        self.forgotten.fetch_add(1, Ordering::SeqCst);
        let mut db = locked(&self.db);
        locked(&self.matchers).clear();
        db.connection
            .execute_batch("DELETE FROM fixes; DELETE FROM streets; VACUUM;")?;
        db.last_at = None;
        Ok(())
    }

    // Opens the file, or deletes and makes it anew when it is unreadable: a lost history is the
    // only way back to a working one.
    fn open_or_replace(file: &Path) -> rusqlite::Result<(Connection, Option<i64>)> {
        let opened = open_connection(file).and_then(|connection| {
            let last_at =
                connection.query_row("SELECT MAX(at) FROM fixes", [], |row| row.get(0))?;
            Ok((connection, last_at))
        });
        match opened {
            Err(error) if corrupt(&error) => {
                eprintln!("walks {}: {error}; starting afresh", file.display());
                let name = file.as_os_str();
                for suffix in ["", "-journal", "-wal", "-shm"] {
                    let mut path = name.to_owned();
                    path.push(suffix);
                    let _ = fs::remove_file(path);
                }
                Ok((open_connection(file)?, None))
            }
            opened => opened,
        }
    }
}

#[uniffi::export]
impl Walks {
    /// Opens (or creates) the walks file at `path`, its folder made if missing, for `regions`
    /// (straight from `cities.json`): a fix outside every region's bounds is never kept.
    ///
    /// A file SQLite can't read (corrupt, or not a database) is deleted with its journal and made
    /// anew, empty. Fixes and streets past their age are deleted by the system clock, as
    /// [`Walks::prune`] does.
    #[uniffi::constructor]
    pub fn open(path: String, regions: Vec<RegionInfo>) -> Result<Arc<Self>, ScenicError> {
        let file = PathBuf::from(&path);
        let failed = |reason: String| ScenicError::Read {
            path: path.clone(),
            reason,
        };
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder).map_err(|error| failed(error.to_string()))?;
        }
        let (connection, last_at) =
            Self::open_or_replace(&file).map_err(|error| failed(error.to_string()))?;
        let walks = Arc::new(Self {
            path: file,
            regions,
            db: Mutex::new(Db {
                connection,
                last_at,
            }),
            matchers: Mutex::new(HashMap::new()),
            settling: Mutex::new(()),
            version: AtomicU64::new(1),
            forgotten: AtomicU64::new(0),
            listeners: Mutex::new(Vec::new()),
        });
        if let Err(error) = walks.try_prune(now_ms() as i64) {
            walks.report(&error);
        }
        Ok(walks)
    }

    /// Queues fixes for the next [`Walks::settle`]: no graph and no network, so it is safe in a
    /// background wake-up.
    ///
    /// A fix outside every region is dropped, and so is one not after the last queued (two
    /// sources may hand in the same fix). Vague and fast fixes are kept, since the matcher's own
    /// handling of them shapes what later fixes count. Queued fixes over seven days old are
    /// deleted unmatched.
    pub fn log(&self, fixes: Vec<WalkFix>) {
        if let Err(error) = self.try_log(&fixes) {
            self.report(&error);
        }
    }

    /// Matches the queued fixes onto their regions' graphs and counts the streets walked. Blocks;
    /// call it off the main thread, one at a time.
    ///
    /// A region's fixes are matched where its graph is on the phone. Only `shown`, the region open
    /// on screen (None in the background), may have its graph fetched; every other region's fixes
    /// wait for it, and are deleted unmatched after seven days. Queued fixes over seven days old
    /// and streets not walked again in 183 days are let go, and listeners are told of any change.
    /// A region's sightings and the deletion of the fixes they came from commit together, so a
    /// failed write leaves those fixes to count on the next settle. `now_ms` is the time in
    /// milliseconds since the epoch.
    pub fn settle(
        &self,
        store: Arc<Store>,
        overlays: Arc<Overlays>,
        shown: Option<String>,
        now_ms: i64,
    ) -> WalkSettle {
        let _settling = locked(&self.settling);
        match self.try_settle(&store, &overlays, shown.as_deref(), now_ms) {
            Ok((settled, changed)) => {
                if changed {
                    self.changed();
                }
                settled
            }
            Err(error) => {
                self.report(&error);
                WalkSettle::default()
            }
        }
    }

    /// Deletes queued fixes over seven days old and streets not walked again in 183 days, as of
    /// `now_ms`, telling listeners if a street went. Cheap and offline: call it whenever the app
    /// comes to the front, whatever the switch says.
    pub fn prune(&self, now_ms: i64) {
        match self.try_prune(now_ms) {
            Ok(true) => self.changed(),
            Ok(false) => {}
            Err(error) => self.report(&error),
        }
    }

    /// Deletes every queued fix, matched or not, and ends the walks in progress; the streets
    /// stay. For when the switch goes off.
    pub fn clear_queue(&self) -> Result<(), ScenicError> {
        let db = locked(&self.db);
        locked(&self.matchers).clear();
        db.connection
            .execute("DELETE FROM fixes", [])
            .map(drop)
            .map_err(|error| self.failed(&error))
    }

    /// How many fixes are queued, waiting for their region's streets: with [`Walks::count`], whether
    /// anything is stored to forget.
    pub fn waiting(&self) -> u32 {
        locked(&self.db)
            .connection
            .query_row("SELECT COUNT(*) FROM fixes", [], |row| row.get(0))
            .unwrap_or_else(|error| {
                self.report(&error);
                0
            })
    }

    /// How many streets are remembered, across every region.
    pub fn count(&self) -> u32 {
        locked(&self.db)
            .connection
            .query_row("SELECT COUNT(*) FROM streets", [], |row| row.get(0))
            .unwrap_or_else(|error| {
                self.report(&error);
                0
            })
    }

    /// Whether some street in `region` still reads as familiar at `now_ms`, which is when the
    /// walked-streets switch and the History layer are offered there.
    pub fn here(&self, region: String, now_ms: i64) -> bool {
        self.records(&region)
            .values()
            .any(|record| familiar_byte(record.decayed(now_ms as f64)) > 0)
    }

    /// Forgets everything: the streets, the queued fixes and the walks in progress, the file
    /// compacted so nothing deleted stays in it.
    pub fn forget(&self) -> Result<(), ScenicError> {
        let forgotten = self.try_forget().map_err(|error| self.failed(&error));
        self.changed();
        forgotten
    }

    /// A number that changes with every change to the remembered streets, for the apps' tile URLs.
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::SeqCst)
    }

    /// Calls `listener` on every change to the remembered streets.
    pub fn subscribe(&self, listener: Arc<dyn WalksListener>) {
        locked(&self.listeners).push(listener);
    }
}

#[cfg(test)]
pub(crate) mod tests;
