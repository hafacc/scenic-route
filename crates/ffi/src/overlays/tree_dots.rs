//! Tree dots: every inventoried tree as a point, as vector tiles at level 13.

use scenic_core::{TREE_DOTS_LEVEL, TileId, encode_tree_dots, tile_overlaps};

use super::Overlays;
use crate::error::ScenicError;

impl Overlays {
    /// One tree-dots vector tile, or `None` at any level but [`TREE_DOTS_LEVEL`] (the style asks
    /// for no other) or where no region's trees are under the tile.
    ///
    /// Trees come from every region offering genus whose box overlaps the tile.
    pub(super) fn tree_dots_tile(&self, tile: TileId) -> Result<Option<Vec<u8>>, ScenicError> {
        if tile.z != TREE_DOTS_LEVEL {
            return Ok(None);
        }
        let mut found = Vec::new();
        for region in &self.regions {
            let bounds = &region.bounds;
            let box_ = [bounds.south, bounds.west, bounds.north, bounds.east];
            if !super::offers(region, "genus") || !tile_overlaps(tile, &[box_]) {
                continue;
            }
            if let Some(file) = self.tree_file(&region.id)
                && let Some(trees) = self.trees(&file)?
            {
                found.push(trees);
            }
        }
        let borrowed: Vec<_> = found.iter().map(AsRef::as_ref).collect();
        Ok((!borrowed.is_empty()).then(|| encode_tree_dots(&borrowed, tile)))
    }
}
