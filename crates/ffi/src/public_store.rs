//! A store over a fake network that serves the web's `web/public`, for tests that read real data.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use scenic_core::{data_index_urls, unit_of};
use serde_json::json;

use crate::error::ScenicError;
use crate::overlays::RegionInfo;
use crate::store::{DownloadCancel, HttpReply, ProgressListener, Store, Transport};

const BASE: &str = "https://public.test/";

// Tests run in parallel and several open the same region's name, so each store needs its own folder.
static OPENED: AtomicUsize = AtomicUsize::new(0);

/// The web's data folder: `SCENIC_PUBLIC_DIR`, else this checkout's `web/public`.
pub(crate) fn public_dir() -> PathBuf {
    std::env::var_os("SCENIC_PUBLIC_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../web/public"),
        PathBuf::from,
    )
}

/// Serves every file of `web/public` under one made-up hash, linking downloads rather than copying.
struct Public {
    root: PathBuf,
    pointer: Vec<u8>,
}

impl Public {
    fn new(root: PathBuf) -> Self {
        let mut units = serde_json::Map::new();
        let mut add = |path: &Path| {
            if let Ok(relative) = path.strip_prefix(&root) {
                let relative = relative.to_string_lossy().replace('\\', "/");
                units.insert(unit_of(&relative), json!("h"));
            }
        };
        walk(&root, &mut |path| {
            // Tile units are three levels deep; listing their folders spares a walk of every tile.
            if path.starts_with(root.join("tiles")) {
                return false;
            }
            add(path);
            true
        });
        for layer in children(&root.join("tiles")) {
            for unit in children(&layer) {
                add(&unit.join("x"));
            }
        }
        let units = serde_json::Value::Object(units);
        let pointer = json!({"base": BASE, "units": units})
            .to_string()
            .into_bytes();
        Self { root, pointer }
    }

    fn file(&self, url: &str) -> Option<PathBuf> {
        let rest = url.strip_prefix(BASE)?.strip_prefix("d/")?;
        let (_, path) = rest.split_once('/')?;
        let file = self.root.join(path);
        file.is_file().then_some(file)
    }
}

fn children(folder: &Path) -> Vec<PathBuf> {
    fs::read_dir(folder).map_or_else(
        |_| Vec::new(),
        |entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .collect()
        },
    )
}

// Visits every file; `visit` returning false skips a folder.
fn walk(folder: &Path, visit: &mut impl FnMut(&Path) -> bool) {
    for path in children(folder) {
        if path.is_dir() {
            if visit(&path) {
                walk(&path, visit);
            }
        } else {
            visit(&path);
        }
    }
}

impl Transport for Public {
    fn get(&self, url: String, _timeout_ms: u32) -> Result<HttpReply, ScenicError> {
        if url == data_index_urls()[0] {
            return Ok(HttpReply {
                status: 200,
                body: self.pointer.clone(),
            });
        }
        if url == format!("{BASE}live/feeds.json") {
            return Ok(HttpReply {
                status: 200,
                body: br#"{"feeds":{},"previous":{},"files":{}}"#.to_vec(),
            });
        }
        Ok(match self.file(&url).and_then(|file| fs::read(file).ok()) {
            Some(body) => HttpReply { status: 200, body },
            None => HttpReply {
                status: 404,
                body: Vec::new(),
            },
        })
    }

    fn download(
        &self,
        url: String,
        to: String,
        _progress: Option<Arc<dyn ProgressListener>>,
        _cancel: Arc<DownloadCancel>,
    ) -> Result<u16, ScenicError> {
        match self.file(&url) {
            Some(file) => {
                std::os::unix::fs::symlink(&file, &to).map_err(|error| ScenicError::Read {
                    path: to,
                    reason: error.to_string(),
                })?;
                Ok(200)
            }
            None => Ok(404),
        }
    }

    fn size(&self, url: String) -> Option<u64> {
        self.file(&url)
            .and_then(|file| fs::metadata(file).ok())
            .map(|metadata| metadata.len())
    }
}

/// A store in a fresh folder that deletes itself, over the web's data.
pub(crate) struct PublicStore {
    /// The store.
    pub store: Arc<Store>,
    root: PathBuf,
}

impl PublicStore {
    /// A store over `web/public`, or None when that folder is absent.
    pub(crate) fn open(name: &str, regions: Vec<RegionInfo>) -> Option<Self> {
        let public = public_dir();
        if !public.join("routing").is_dir() {
            return None;
        }
        let root = std::env::temp_dir().join(format!(
            "scenic-public-{name}-{}-{}",
            std::process::id(),
            OPENED.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        let store = Store::open(
            root.display().to_string(),
            Arc::new(Public::new(public)),
            regions,
        )
        .expect("a store");
        Some(Self { store, root })
    }
}

impl Drop for PublicStore {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
