//! The History layer (`walks-heat`): a glow along this device's walks in the layer's one color,
//! drawn from [`Walks`] on the spot.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use scenic_core::{
    Cut, FamiliarField, Graph, HeatLine, TILE_SIZE, TREE_COVER_MIN_ZOOM, Theme, TileId, draw_wash,
    encode_png, heat_alpha, heat_lines, walk_ramp,
};

use super::{Overlays, RegionInfo};
use crate::error::ScenicError;
use crate::walks::{Walks, now_ms};

// Past every zoom the map asks for.
const MAX_ZOOM: u32 = 22;
// A screenful and the levels a pinch passes through, so a theme flip only colors them again.
const HEAT_TILE_LIMIT: usize = 64;

type HeatTile = Option<Arc<Vec<u8>>>;

/// One region's walks as drawn for one version of the streets.
struct Drawn {
    graph: Arc<Graph>,
    lines: Vec<HeatLine>,
    // Tiles as RGBA, white with the heat as alpha; None where cold.
    heat: Mutex<VecDeque<(TileId, HeatTile)>>,
}

impl Drawn {
    fn heat_tile(&self, tile: TileId) -> HeatTile {
        let mut kept = self.heat.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(index) = kept.iter().position(|(id, _)| *id == tile) {
            let entry = kept.remove(index).expect("a kept tile");
            let pixels = entry.1.clone();
            kept.push_back(entry);
            return pixels;
        }
        let alpha = heat_alpha(&self.lines, tile.z, tile.x, tile.y);
        let pixels = alpha.iter().any(|&value| value != 0).then(|| {
            Arc::new(
                alpha
                    .iter()
                    .flat_map(|&value| [255, 255, 255, value])
                    .collect(),
            )
        });
        kept.push_back((tile, pixels.clone()));
        while kept.len() > HEAT_TILE_LIMIT {
            kept.pop_front();
        }
        pixels
    }
}

/// The walks the History layer draws, and what was drawn from them per region.
#[derive(Default)]
pub(crate) struct WalkLayers {
    walks: Mutex<Option<Arc<Walks>>>,
    drawn: Mutex<HashMap<String, KeptDrawing>>,
}

// The streets' version a region was drawn at, and the drawing (None with no streets).
type KeptDrawing = (u64, Option<Arc<Drawn>>);

impl Overlays {
    // The region's walks drawn for the streets' current version and the graph in force.
    fn walks_drawn(&self, region: &RegionInfo) -> Result<Option<Arc<Drawn>>, ScenicError> {
        let Some(walks) = self
            .walk_layers
            .walks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        else {
            return Ok(None);
        };
        let version = walks.version();
        let kept = self
            .walk_layers
            .drawn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&region.id)
            .filter(|(drawn_at, _)| *drawn_at == version)
            .map(|(_, drawn)| drawn.clone());
        match kept {
            Some(None) => return Ok(None),
            Some(Some(drawn)) => {
                let current = self.graph(&region.id)?;
                if current.is_some_and(|graph| Arc::ptr_eq(&graph, &drawn.graph)) {
                    return Ok(Some(drawn));
                }
            }
            None => {}
        }
        let records = walks.records(&region.id);
        if records.is_empty() {
            self.keep_walks(region, version, None);
            return Ok(None);
        }
        // Only a region with streets reads its graph, which they were matched on.
        let Some(graph) = self.graph(&region.id)? else {
            return Ok(None);
        };
        let drawn = FamiliarField::build(&graph, &records, now_ms()).map(|field| {
            Arc::new(Drawn {
                lines: heat_lines(&graph, &field),
                graph: Arc::clone(&graph),
                heat: Mutex::new(VecDeque::new()),
            })
        });
        self.keep_walks(region, version, drawn.clone());
        Ok(drawn)
    }

    fn keep_walks(&self, region: &RegionInfo, version: u64, drawn: Option<Arc<Drawn>>) {
        self.walk_layers
            .drawn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(region.id.clone(), (version, drawn));
    }

    /// One heat tile as a PNG, or `None` where nothing was walked.
    pub(super) fn walks_heat_tile(
        &self,
        tile: TileId,
        dark: bool,
        ratio: u32,
    ) -> Result<Option<Vec<u8>>, ScenicError> {
        if !(TREE_COVER_MIN_ZOOM..=MAX_ZOOM).contains(&tile.z) {
            return Ok(None);
        }
        let Some(region) = self.region_at(tile, super::WALKS) else {
            return Ok(None);
        };
        let Some(drawn) = self.walks_drawn(region)? else {
            return Ok(None);
        };
        let Some(pixels) = drawn.heat_tile(tile) else {
            return Ok(None);
        };
        let theme = if dark { Theme::Dark } else { Theme::Light };
        // Every level is drawn from the lines, so none is magnified.
        let cut = Cut::new(MAX_ZOOM, tile);
        Ok(
            draw_wash(&cut, &[Some(&pixels)], &walk_ramp(theme), ratio).map(|pixels| {
                let side = TILE_SIZE * ratio as usize;
                encode_png(side, side, &pixels)
            }),
        )
    }
}

#[uniffi::export]
impl Overlays {
    /// Draws the History layer (`walks-heat`) from `walks`; `None` leaves it empty.
    pub fn set_walks(&self, walks: Option<Arc<Walks>>) {
        *self
            .walk_layers
            .walks
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = walks;
        self.walk_layers
            .drawn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}
