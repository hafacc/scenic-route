//! What the street and tree overlays keep decoded between tiles: street chunks, each region's
//! trees, and the commercial and tree cover models built from them.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use scenic_core::{StreetSegment, Trees, decode_street_chunk};

use super::Overlays;
use crate::error::ScenicError;

// A z12 chunk covers a screen or more, so a few dozen hold any pan, as the web keeps them.
const CHUNK_LIMIT: usize = 48;

// New York's trees decode to tens of megabytes; two regions let a pan across an edge not thrash.
const TREES_LIMIT: usize = 2;

// Only the commercial segments are kept, so a wide overview's chunks fit, as the web keeps them.
const COMMERCIAL_LIMIT: usize = 512;

// As many as the graphs kept, which each region's tree cover is cut along.
const TREE_COVER_LIMIT: usize = 2;

/// The most recently used values by key, the oldest dropped past a limit.
pub(crate) struct Recent<Value> {
    limit: usize,
    kept: Mutex<VecDeque<(String, Value)>>,
}

impl<Value: Clone> Recent<Value> {
    /// Keeps up to `limit` values.
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            limit,
            kept: Mutex::new(VecDeque::new()),
        }
    }

    /// The value kept for `key`, moved to the newest, or one made by `make` and kept.
    ///
    /// `make` runs unlocked, so two threads asking at once may both make it; the second is kept.
    pub(crate) fn get_or_make(
        &self,
        key: &str,
        make: impl FnOnce() -> Result<Value, ScenicError>,
    ) -> Result<Value, ScenicError> {
        let found = {
            let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
            let index = kept.iter().position(|(held, _)| held == key);
            index.and_then(|index| kept.remove(index)).map(|entry| {
                let value = entry.1.clone();
                kept.push_back(entry);
                value
            })
        };
        if let Some(value) = found {
            Ok(value)
        } else {
            let value = make()?;
            let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
            kept.retain(|(held, _)| held != key);
            kept.push_back((key.to_owned(), value.clone()));
            while kept.len() > self.limit {
                kept.pop_front();
            }
            Ok(value)
        }
    }
}

/// A z12 street chunk's `(x, y)` and its segments.
pub(crate) type LoadedChunk = ((i64, i64), Arc<Vec<StreetSegment>>);

/// The street and tree overlays' decoded data.
pub(crate) struct StreetData {
    chunks: Recent<Arc<Vec<StreetSegment>>>,
    trees: Recent<Option<Arc<Trees>>>,
    pub(super) tree_covers: Recent<super::tree_cover_lines::KeptTreeCover>,
    // Per z12 chunk, its segments the commercial gate passes.
    pub(super) commercial: Recent<Arc<Vec<StreetSegment>>>,
    // Per region id, its tree file where the manifest offers genus, read from it once.
    tree_files: OnceLock<Vec<(String, String)>>,
}

impl StreetData {
    /// Nothing decoded yet.
    pub(crate) fn new() -> Self {
        Self {
            chunks: Recent::new(CHUNK_LIMIT),
            trees: Recent::new(TREES_LIMIT),
            tree_covers: Recent::new(TREE_COVER_LIMIT),
            commercial: Recent::new(COMMERCIAL_LIMIT),
            tree_files: OnceLock::new(),
        }
    }
}

impl Overlays {
    /// The street chunk filed at z12 `(x, y)`, empty where the deploy has none (water, or off
    /// the world's edge).
    pub(super) fn street_chunk(
        &self,
        (x, y): (i64, i64),
    ) -> Result<Arc<Vec<StreetSegment>>, ScenicError> {
        if x < 0 || y < 0 {
            return Ok(Arc::new(Vec::new()));
        }
        let path = format!("streets/{x}/{y}.bin");
        self.street_data.chunks.get_or_make(&path, || {
            Ok(Arc::new(match self.files.read(path.clone())? {
                Some(bytes) => decode_street_chunk(&bytes)?,
                None => Vec::new(),
            }))
        })
    }

    /// A region's street trees (`trees/<file>` as the tree data manifest names it), or `None`
    /// where the manifest names none or the deploy lacks the file.
    pub(super) fn trees(&self, file: &str) -> Result<Option<Arc<Trees>>, ScenicError> {
        let path = format!("trees/{file}");
        self.street_data.trees.get_or_make(&path, || {
            Ok(match self.files.read(path.clone())? {
                Some(bytes) => Some(Arc::new(Trees::decode(&bytes)?)),
                None => None,
            })
        })
    }

    /// The tree file of `region` (such as `nyc.bin`) where the manifest gives it a genus table.
    pub(super) fn tree_file(&self, region: &str) -> Option<String> {
        self.street_data
            .tree_files
            .get_or_init(|| {
                let manifest: serde_json::Value =
                    serde_json::from_slice(&self.manifest).unwrap_or_default();
                manifest["cities"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|city| !city["field"]["genus"].is_null())
                    .filter_map(|city| {
                        Some((
                            city["id"].as_str()?.to_owned(),
                            city["field"]["trees"]["file"].as_str()?.to_owned(),
                        ))
                    })
                    .collect()
            })
            .iter()
            .find(|(id, _)| id == region)
            .map(|(_, file)| file.clone())
    }

    /// The street chunks `chunks` names, paired with their segments; one of `own` must load, a
    /// neighbor that fails only feeds the margin, so it is left empty.
    pub(super) fn street_chunks(
        &self,
        chunks: &[(i64, i64)],
        own: &[(i64, i64)],
    ) -> Result<Vec<LoadedChunk>, ScenicError> {
        chunks
            .iter()
            .map(|&chunk| match self.street_chunk(chunk) {
                Ok(segments) => Ok((chunk, segments)),
                Err(error) if own.contains(&chunk) => Err(error),
                Err(_) => Ok((chunk, Arc::new(Vec::new()))),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_oldest_value_goes_first() {
        let recent = Recent::new(2);
        let made = Mutex::new(Vec::new());
        let get = |key: &str| {
            recent
                .get_or_make(key, || {
                    made.lock().expect("made").push(key.to_owned());
                    Ok(key.len())
                })
                .expect("made")
        };
        assert_eq!(get("a"), 1);
        assert_eq!(get("bb"), 2);
        assert_eq!(get("a"), 1);
        assert_eq!(get("ccc"), 3);
        // "bb" was the least recently used, so it is made again.
        assert_eq!(get("bb"), 2);
        assert_eq!(*made.lock().expect("made"), ["a", "bb", "ccc", "bb"]);
    }
}
