//! The tree cover pyramid: the tiler's low-zoom pyramid of the cover in the layer's one color,
//! magnified to stand in until the apps draw the cover's lines.

use scenic_core::{
    Cut, TILE_SIZE, TREE_COVER_MAX_NATIVE_ZOOM, TREE_COVER_MIN_ZOOM, Theme, TileId, draw_wash,
    encode_png, tree_cover_opacity, tree_cover_ramp,
};

use super::clock::local_clock;
use super::{Decoded, Overlays};
use crate::error::ScenicError;

// Past this the magnified source pixels are smaller than a screen pixel's share of nothing.
const MAX_ZOOM: u32 = 22;

impl Overlays {
    /// One tree cover pyramid tile as a PNG, or `None` where there is no cover to draw.
    pub(super) fn tree_cover_tile(
        &self,
        tile: TileId,
        dark: bool,
        ratio: u32,
    ) -> Result<Option<Vec<u8>>, ScenicError> {
        if !(TREE_COVER_MIN_ZOOM..=MAX_ZOOM).contains(&tile.z) {
            return Ok(None);
        }
        let Some(region) = self.region_at(tile, "treecover") else {
            return Ok(None);
        };
        let cut = Cut::new(TREE_COVER_MAX_NATIVE_ZOOM, tile);
        let decoded = cut
            .sources()
            .into_iter()
            .map(|source| {
                source.map_or(Ok(None), |TileId { z, x, y }| {
                    self.decoded(&format!("tiles/tree-cover/{}/{z}/{x}/{y}.webp", region.id))
                })
            })
            .collect::<Result<Vec<Decoded>, ScenicError>>()?;
        let sources: Vec<Option<&[u8]>> = decoded
            .iter()
            .map(|pixels| pixels.as_deref().map(Vec::as_slice))
            .collect();
        let theme = if dark { Theme::Dark } else { Theme::Light };
        Ok(
            draw_wash(&cut, &sources, &tree_cover_ramp(theme), ratio).map(|pixels| {
                let side = TILE_SIZE * ratio as usize;
                encode_png(side, side, &pixels)
            }),
        )
    }
}

#[uniffi::export]
impl Overlays {
    /// The opacity of the tree cover layer, the pyramid and its lines alike, in `region` at the
    /// instant `epoch_ms`: the share of rain a crown keeps off on the region's local day, 0.15 bare
    /// to 0.35 in leaf, all year in an evergreen region; 1 for a region not given.
    ///
    /// The web sets it on the pyramid's raster layer up to tile zoom 13 and fades it out to 14,
    /// where the lines take over at the same opacity, so the season moves only the opacity.
    pub fn tree_cover_opacity(&self, region: String, epoch_ms: i64) -> f64 {
        self.regions
            .iter()
            .find(|info| info.id == region)
            .map_or(1.0, |info| {
                tree_cover_opacity(&local_clock(&info.time_zone, epoch_ms), info.evergreen)
            })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, PoisonError};

    use super::super::tests::regions;
    use super::super::{DataFiles, fixture};
    use super::*;

    // The source tiles of shared/fixtures/tree-cover-nyc/, counting reads.
    struct Fixtures(Mutex<usize>);

    impl DataFiles for Fixtures {
        fn read(&self, path: String) -> Result<Option<Vec<u8>>, ScenicError> {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
            Ok(std::fs::read(fixture("tree-cover-nyc/sources").join(path)).ok())
        }
    }

    #[test]
    fn the_pyramid_stands_in_magnified() {
        let files = Arc::new(Fixtures(Mutex::new(0)));
        let overlays = Overlays::new(files.clone(), regions(), Vec::new());
        let png = overlays
            .tile("tree-cover-pyramid".to_owned(), 15, 9651, 12311, false, 2)
            .expect("drawn")
            .expect("cover here");
        assert_eq!(&png[16..24], &[0, 0, 2, 0, 0, 0, 2, 0]);
        assert_eq!(*files.0.lock().expect("count"), 9);
    }

    #[test]
    fn the_opacity_follows_each_regions_season() {
        let overlays = Overlays::new(Arc::new(Fixtures(Mutex::new(0))), regions(), Vec::new());
        // 2026-01-15 and 2026-07-15, noon UTC.
        let (january, july) = (1_768_478_400_000, 1_784_116_800_000);
        assert!((overlays.tree_cover_opacity("nyc".to_owned(), january) - 0.15).abs() < 1e-12);
        assert!((overlays.tree_cover_opacity("nyc".to_owned(), july) - 0.35).abs() < 1e-12);
        assert_eq!(overlays.tree_cover_opacity("sf".to_owned(), january), 0.35);
        assert_eq!(
            overlays.tree_cover_opacity("atlantis".to_owned(), july),
            1.0
        );
    }
}
