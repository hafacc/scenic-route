//! The commercial wash: low-rise shopping streets as soft translucent bands.

use std::sync::Arc;

use scenic_core::{
    StreetSegment, TILE_SIZE, Theme, TileId, chunks_around, commercial_margin, commercial_segments,
    draw_commercial, encode_png,
};

use super::Overlays;
use crate::error::ScenicError;

impl Overlays {
    // The commercial segments of the z12 street chunk at `(x, y)`; none where the deploy has no
    // signals for it.
    fn commercial_chunk(&self, (x, y): (i64, i64)) -> Result<Arc<Vec<StreetSegment>>, ScenicError> {
        let path = format!("commercial/{x}/{y}.bin");
        self.street_data.commercial.get_or_make(&path, || {
            let segments = self.street_chunk((x, y))?;
            let Some(bytes) = self.files.read(path.clone())? else {
                return Ok(Arc::new(Vec::new()));
            };
            let gate = commercial_segments(&bytes, segments.len())?;
            Ok(Arc::new(
                segments
                    .iter()
                    .zip(gate)
                    .filter(|(_, open)| *open)
                    .map(|(segment, _)| segment.clone())
                    .collect(),
            ))
        })
    }

    /// One commercial wash tile as a PNG, or `None` where no band comes near it.
    ///
    /// A chunk under the tile that fails to load fails the tile; a neighbor only feeds the
    /// margin, so one that fails is left out.
    pub(super) fn commercial_tile(
        &self,
        tile: TileId,
        dark: bool,
        ratio: u32,
    ) -> Result<Option<Vec<u8>>, ScenicError> {
        let own = chunks_around(tile, 0.0);
        let mut chunks = Vec::new();
        for chunk in chunks_around(tile, commercial_margin(tile)) {
            match self.commercial_chunk(chunk) {
                Ok(segments) => chunks.push(segments),
                Err(error) if own.contains(&chunk) => return Err(error),
                Err(_) => {}
            }
        }
        let segments: Vec<&StreetSegment> = chunks.iter().flat_map(|chunk| chunk.iter()).collect();
        if segments.is_empty() {
            return Ok(None);
        }
        let theme = if dark { Theme::Dark } else { Theme::Light };
        let side = TILE_SIZE * ratio as usize;
        Ok(draw_commercial(tile, &segments, theme, ratio)
            .map(|pixels| encode_png(side, side, &pixels)))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, PoisonError};

    use super::super::tests::regions;
    use super::super::{DataFiles, fixture};
    use super::*;

    // The data files of shared/fixtures/commercial/, listing the paths read.
    struct Fixtures(Mutex<Vec<String>>);

    impl DataFiles for Fixtures {
        fn read(&self, path: String) -> Result<Option<Vec<u8>>, ScenicError> {
            let bytes = std::fs::read(fixture("commercial/sources").join(&path)).ok();
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(path);
            Ok(bytes)
        }
    }

    #[test]
    fn a_shopping_street_draws_and_its_chunk_is_kept() {
        let files = Arc::new(Fixtures(Mutex::new(Vec::new())));
        let overlays = Overlays::new(files.clone(), regions(), Vec::new());
        for _ in 0..2 {
            let png = overlays
                .tile("commercial".to_owned(), 16, 19_291, 24_661, true, 2)
                .expect("drawn")
                .expect("bands here");
            assert_eq!(&png[16..24], &[0, 0, 2, 0, 0, 0, 2, 0]);
        }
        let reads = files.0.lock().expect("reads");
        assert_eq!(
            *reads,
            ["streets/1205/1541.bin", "commercial/1205/1541.bin"]
        );
    }

    #[test]
    fn streets_with_no_signals_draw_nothing() {
        let files = Arc::new(Fixtures(Mutex::new(Vec::new())));
        let overlays = Overlays::new(files, regions(), Vec::new());
        assert_eq!(
            overlays.tile("commercial".to_owned(), 16, 19_301, 24_629, false, 1),
            Ok(None)
        );
    }
}
