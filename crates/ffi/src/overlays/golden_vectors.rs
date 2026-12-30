//! Device-made vector tiles against the web's encoding of the same tiles
//! (`shared/fixtures/vectors/`, written by `web/scripts/golden-vectors.ts`): byte for byte.
//!
//! A tile is checked where its data files are at hand with the contents the web read: kept in the
//! fixture, or under `PUBLIC` (default `web/public`, the main checkout's untracked data). The rest
//! are skipped and listed; a kept tile is never skipped.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use sha2::{Digest, Sha256};

use super::tests::regions;
use super::{DataFiles, Overlays, fixture};
use crate::error::ScenicError;

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn public() -> PathBuf {
    std::env::var_os("PUBLIC").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../web/public"),
        PathBuf::from,
    )
}

// One tile's data files: the fixture's copies first, then PUBLIC, each checked against the hash
// the web read; a file read that differs marks the tile stale.
struct Inputs {
    kept: PathBuf,
    expected: BTreeMap<String, String>,
    stale: Mutex<Vec<String>>,
}

impl DataFiles for Inputs {
    fn read(&self, path: String) -> Result<Option<Vec<u8>>, ScenicError> {
        let bytes = std::fs::read(self.kept.join(&path))
            .or_else(|_| std::fs::read(public().join(&path)))
            .ok();
        let found = bytes.as_deref().map(hex);
        if found.as_ref() != self.expected.get(&path) {
            self.stale
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(path.clone());
        }
        Ok(bytes)
    }
}

#[test]
fn vector_tiles_match_the_web() {
    let dir = fixture("vectors");
    let index: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("tiles.json")).expect("tiles.json"))
            .expect("JSON");
    let manifest = std::fs::read(fixture("../tree-cover-manifest.json")).expect("the manifest");
    let mut failures = Vec::new();
    for tile in index.as_array().expect("tiles") {
        let source = tile["source"].as_str().expect("a source");
        let number = |key: &str| u32::try_from(tile[key].as_u64().expect("a number")).expect("u32");
        let (z, x, y) = (number("z"), number("x"), number("y"));
        let kept = tile["kept"].as_bool().unwrap_or(false);
        let files = Arc::new(Inputs {
            kept: dir.join(source).join("sources"),
            expected: tile["inputs"]
                .as_object()
                .expect("inputs")
                .iter()
                .map(|(path, hash)| (path.clone(), hash.as_str().expect("a hash").to_owned()))
                .collect(),
            stale: Mutex::new(Vec::new()),
        });
        let overlays = Overlays::new(files.clone(), regions(), manifest.clone());
        let started = std::time::Instant::now();
        let drawn = overlays
            .encoded_tile(source.to_owned(), z, x, y, false, 1)
            .expect("encoded")
            .unwrap_or_default();
        let cold = started.elapsed();
        let started = std::time::Instant::now();
        overlays
            .encoded_tile(source.to_owned(), z, x, y, false, 1)
            .expect("encoded again");
        let warm = started.elapsed();
        let stale = files.stale.lock().unwrap_or_else(PoisonError::into_inner);
        if !stale.is_empty() {
            assert!(!kept, "{source} {z}/{x}/{y}: kept data differs: {stale:?}");
            println!("{source} {z}/{x}/{y}: skipped, data differs: {stale:?}");
            continue;
        }
        let matches = hex(&drawn) == tile["sha256"].as_str().expect("a hash");
        println!(
            "{source} {z}/{x}/{y}: {} bytes in {cold:?} cold, {warm:?} warm, {}",
            drawn.len(),
            if matches { "same" } else { "DIFFERENT" }
        );
        if !matches {
            let path = std::env::temp_dir().join(format!("scenic-{source}-{z}-{x}-{y}.mvt"));
            std::fs::write(&path, &drawn).expect("a temporary file");
            failures.push(format!(
                "{source} {z}/{x}/{y}: {} bytes against the web's {}, written to {}",
                drawn.len(),
                tile["size"],
                path.display()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
