//! Release timings of the heavy overlays on representative Midtown tiles, from the data under
//! `PUBLIC` (default `web/public`). Ignored by default; run with
//! `cargo test --release -p scenic-ffi timings -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use super::tests::regions;
use super::{DataFiles, Overlays, fixture};
use crate::error::ScenicError;

struct Public(PathBuf);

impl DataFiles for Public {
    fn read(&self, path: String) -> Result<Option<Vec<u8>>, ScenicError> {
        Ok(std::fs::read(self.0.join(path)).ok())
    }
}

#[test]
#[ignore = "a benchmark over the untracked data"]
fn timings() {
    let public = std::env::var_os("PUBLIC").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../web/public"),
        PathBuf::from,
    );
    let manifest = std::fs::read(fixture("../tree-cover-manifest.json")).expect("the manifest");
    let tiles: &[(&str, u32, u32, u32)] = &[
        ("street-score", 12, 1206, 1539),
        ("genus", 13, 2412, 3078),
        ("genus", 14, 4824, 6157),
        ("genus", 15, 9649, 12314),
        ("genus", 16, 19299, 24629),
        ("commercial", 13, 2412, 3078),
        ("commercial", 14, 4824, 6157),
        ("commercial", 15, 9649, 12314),
        ("commercial", 16, 19299, 24629),
    ];
    let only = std::env::var("ONLY").ok();
    for &(source, z, x, y) in tiles {
        if only
            .as_deref()
            .is_some_and(|name| name != format!("{source}-{z}"))
        {
            continue;
        }
        for ratio in [1, 2] {
            let overlays = Overlays::new(
                Arc::new(Public(public.clone())),
                regions(),
                manifest.clone(),
            );
            let time = || {
                let started = Instant::now();
                let drawn = overlays
                    .tile(source.to_owned(), z, x, y, false, ratio)
                    .expect("drawn");
                (started.elapsed(), drawn.map_or(0, |bytes| bytes.len()))
            };
            let (cold, size) = time();
            let (mut warm, _) = time();
            for _ in 0..std::env::var("REPEAT").map_or(0, |count| count.parse().unwrap_or(0)) {
                warm = warm.min(time().0);
            }
            println!(
                "{source} {z}/{x}/{y} ratio {ratio}: {cold:?} cold, {warm:?} warm, {size} bytes"
            );
        }
    }
}
