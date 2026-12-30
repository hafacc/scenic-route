//! Tree cover lines: the stretches of path under a crown, as vector tiles at level 12.
//!
//! The date fade is the layer's opacity, which the app sets; nothing here depends on the time.

use std::sync::{Arc, Mutex, PoisonError};

use scenic_core::{
    CanopyRuns, TREE_COVER_LEVEL, TileId, TreeCover, encode_tree_cover, tile_overlaps,
};

use super::{Overlays, RegionInfo, offers};
use crate::error::ScenicError;

/// A region's tree cover, cut a cell at a time; `None` where the deploy lacks its graph or runs.
pub(crate) type KeptTreeCover = Option<Arc<Mutex<TreeCover>>>;

impl Overlays {
    // The region's canopy runs indexed along its graph, kept for the next tile.
    fn tree_cover(&self, region: &RegionInfo) -> Result<KeptTreeCover, ScenicError> {
        self.street_data.tree_covers.get_or_make(&region.id, || {
            let Some(graph) = self.graph(&region.id)? else {
                return Ok(None);
            };
            let Some(bytes) = self
                .files
                .read(format!("routing/{}.canopy.bin", region.id))?
            else {
                return Ok(None);
            };
            let center_lat = (region.bounds.south + region.bounds.north) / 2.0;
            Ok(Some(Arc::new(Mutex::new(TreeCover::new(
                &graph,
                CanopyRuns::decode(bytes)?,
                center_lat,
            )))))
        })
    }

    /// One tree-cover vector tile, or `None` at any level but [`TREE_COVER_LEVEL`] (the style asks
    /// for no other) or where no region offering tree cover has lines under the tile.
    pub(super) fn tree_cover_lines_tile(
        &self,
        tile: TileId,
    ) -> Result<Option<Vec<u8>>, ScenicError> {
        if tile.z != TREE_COVER_LEVEL {
            return Ok(None);
        }
        let mut features = Vec::new();
        for region in &self.regions {
            let bounds = &region.bounds;
            let box_ = [bounds.south, bounds.west, bounds.north, bounds.east];
            if !offers(region, "treecover") || !tile_overlaps(tile, &[box_]) {
                continue;
            }
            let (Some(cover), Some(graph)) = (self.tree_cover(region)?, self.graph(&region.id)?)
            else {
                continue;
            };
            features.extend(
                cover
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .features(&graph, tile),
            );
        }
        Ok((!features.is_empty()).then(|| encode_tree_cover(&features)))
    }
}
