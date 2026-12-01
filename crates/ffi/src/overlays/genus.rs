//! The genus wash: which genus of tree the canopy is, by hue, with the sidewalks drawn through it.

use std::sync::PoisonError;
use std::sync::atomic::Ordering;

use scenic_core::{
    CANOPY_MAX_NATIVE_ZOOM, Cut, GENUS_LAYERS, GENUS_MAX_NATIVE_ZOOM, GENUS_MIN_STREET_ZOOM,
    GENUS_MIN_ZOOM, GENUS_PALETTE, OTHER_GENUS_ID, TILE_SIZE, Theme, TileId, canopy_ramp,
    chunks_around, draw_genus, encode_png, sidewalk_margin,
};

use super::{Decoded, Overlays};
use crate::error::ScenicError;

fn borrow(sources: &[Decoded]) -> Vec<Option<&[u8]>> {
    sources
        .iter()
        .map(|pixels| pixels.as_deref().map(Vec::as_slice))
        .collect()
}

/// One row of the genus legend (components/tree-legend.svelte).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct GenusRow {
    /// The genus id, the bit [`Overlays::set_genus_enabled`] takes.
    pub id: u8,
    /// Its name, such as "Oak".
    pub common: String,
    /// Its swatch, as "#rrggbb".
    pub color: String,
}

/// The one color every tree takes while the genus key is folded, as "#rrggbb": the canopy key's.
#[uniffi::export]
pub fn plain_tree_color(dark: bool) -> String {
    let theme = if dark { Theme::Dark } else { Theme::Light };
    // The stop a leafy street lands on, as in web/src/theme/palette.ts's `canopySwatch`.
    let [red, green, blue] = canopy_ramp(theme).stops[4];
    format!("#{red:02x}{green:02x}{blue:02x}")
}

/// A genus palette entry as "#rrggbb".
pub(super) fn palette_css(index: usize) -> String {
    format!("#{:06x}", GENUS_PALETTE[index.min(GENUS_PALETTE.len() - 1)])
}

// Past this the magnified source pixels are smaller than a screen pixel's share of nothing.
const MAX_ZOOM: u32 = 22;

impl Overlays {
    // The decoded tiles of a cut over the pyramid `template` names (`{z}/{x}/{y}` filled in).
    fn cut_sources(&self, cut: &Cut, template: &str) -> Result<Vec<Decoded>, ScenicError> {
        cut.sources()
            .into_iter()
            .map(|source| {
                source.map_or(Ok(None), |TileId { z, x, y }| {
                    self.decoded(&template.replace("{z}/{x}/{y}", &format!("{z}/{x}/{y}")))
                })
            })
            .collect()
    }

    /// One genus wash tile as a PNG, with the genera [`Overlays::set_genus_enabled`] shows, or `None` where there is no canopy
    /// to shape it.
    ///
    /// The canopy is read first: bare ground reads no genus layers or sidewalks. Sidewalks are
    /// drawn from tile zoom 13; a street chunk that fails to load leaves the wash under it.
    pub(super) fn genus_tile(
        &self,
        tile: TileId,
        dark: bool,
        ratio: u32,
    ) -> Result<Option<Vec<u8>>, ScenicError> {
        if !(GENUS_MIN_ZOOM..=MAX_ZOOM).contains(&tile.z) {
            return Ok(None);
        }
        let canopy = self.cut_sources(
            &Cut::new(CANOPY_MAX_NATIVE_ZOOM, tile),
            "tiles/canopy/{z}/{x}/{y}.webp",
        )?;
        if canopy.iter().all(Option::is_none) {
            return Ok(None);
        }
        let plain = self.genus_plain.load(Ordering::Relaxed);
        let genus_cut = Cut::new(GENUS_MAX_NATIVE_ZOOM, tile);
        let layers = (0..if plain { 0 } else { GENUS_LAYERS })
            .map(|layer| {
                self.cut_sources(
                    &genus_cut,
                    &format!("tiles/genus-field/{layer}/{{z}}/{{x}}/{{y}}.webp"),
                )
            })
            .collect::<Result<Vec<_>, ScenicError>>()?;
        let chunks = if tile.z >= GENUS_MIN_STREET_ZOOM {
            let around = chunks_around(tile, sidewalk_margin(tile));
            self.street_chunks(&around, &around).unwrap_or_default()
        } else {
            Vec::new()
        };
        let streets: Vec<_> = chunks
            .iter()
            .flat_map(|(_, segments)| segments.iter())
            .collect();
        let layers: Vec<_> = layers.iter().map(|sources| borrow(sources)).collect();
        let theme = if dark { Theme::Dark } else { Theme::Light };
        let side = TILE_SIZE * ratio as usize;
        // Read apart from the draw: a guard taken in its arguments is held until the tile is
        // encoded, and the map's legend waits on it.
        let enabled = *self
            .genus_enabled
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Ok(draw_genus(
            tile,
            &layers,
            &borrow(&canopy),
            &streets,
            theme,
            enabled,
            plain,
            ratio,
        )
        .map(|pixels| encode_png(side, side, &pixels)))
    }
}

#[uniffi::export]
impl Overlays {
    /// Shows only the genera with bit `id` set in `mask` in the genus wash; every genus is on
    /// until this is called. A genus switched off takes its share of the cover with it, as the
    /// web's genus filter does. The app re-requests the genus tiles after a change.
    pub fn set_genus_enabled(&self, mask: u16) {
        *self
            .genus_enabled
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = mask;
    }

    /// Draws every tree in the genus wash in the canopy's own colors, whatever its genus or the
    /// genera enabled, while `plain`. The app re-requests the genus tiles after a change.
    pub fn set_genus_plain(&self, plain: bool) {
        self.genus_plain.store(plain, Ordering::Relaxed);
    }

    /// The genus legend's rows for `region`: the manifest's genera in rank order, then
    /// "Other / unmapped"; empty for a region without a genus field.
    pub fn genus_legend(&self, region: String) -> Vec<GenusRow> {
        let manifest: serde_json::Value =
            serde_json::from_slice(&self.manifest).unwrap_or_default();
        let Some(cities) = manifest["cities"].as_array() else {
            return Vec::new();
        };
        let Some(table) = cities
            .iter()
            .find(|city| city["id"] == region.as_str())
            .and_then(|city| city["field"]["genus"]["table"].as_array())
        else {
            return Vec::new();
        };
        let named = table.iter().enumerate().map(|(id, entry)| GenusRow {
            id: id as u8,
            common: entry["common"].as_str().unwrap_or_default().to_owned(),
            color: palette_css(id),
        });
        named
            .chain(std::iter::once(GenusRow {
                id: OTHER_GENUS_ID as u8,
                common: "Other / unmapped".to_owned(),
                color: palette_css(OTHER_GENUS_ID),
            }))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, PoisonError};

    use super::super::tests::regions;
    use super::super::{DataFiles, fixture};
    use super::*;

    // The data files of shared/fixtures/genus/, listing the paths read.
    struct Fixtures(Mutex<Vec<String>>);

    impl DataFiles for Fixtures {
        fn read(&self, path: String) -> Result<Option<Vec<u8>>, ScenicError> {
            let bytes = std::fs::read(fixture("genus/sources").join(&path)).ok();
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(path);
            Ok(bytes)
        }
    }

    #[test]
    fn a_tile_with_sidewalks_draws_at_its_ratio() {
        let files = Arc::new(Fixtures(Mutex::new(Vec::new())));
        let overlays = Overlays::new(files.clone(), regions(), Vec::new());
        let png = overlays
            .tile("genus".to_owned(), 17, 21_073, 50_673, false, 2)
            .expect("drawn")
            .expect("genus here");
        assert_eq!(&png[1..4], b"PNG");
        assert_eq!(&png[16..24], &[0, 0, 2, 0, 0, 0, 2, 0]);
        let reads = files.0.lock().expect("reads");
        assert!(reads.iter().any(|path| path == "streets/658/1583.bin"));
        assert_eq!(reads[0], "tiles/canopy/15/5267/12667.webp");
    }

    #[test]
    fn a_genus_switched_off_changes_the_wash() {
        let files = Arc::new(Fixtures(Mutex::new(Vec::new())));
        let overlays = Overlays::new(files, regions(), Vec::new());
        let draw = || overlays.tile("genus".to_owned(), 17, 21_073, 50_673, false, 1);
        let all = draw();
        overlays.set_genus_enabled(0);
        assert_ne!(draw(), all);
        overlays.set_genus_enabled(scenic_core::ALL_GENERA);
        assert_eq!(draw(), all);
    }

    #[test]
    fn plain_ignores_the_genera_and_reads_none() {
        let files = Arc::new(Fixtures(Mutex::new(Vec::new())));
        let overlays = Overlays::new(files.clone(), regions(), Vec::new());
        let draw = || overlays.tile("genus".to_owned(), 17, 21_073, 50_673, false, 1);
        overlays.set_genus_plain(true);
        let plain = draw();
        overlays.set_genus_enabled(0);
        assert_eq!(draw(), plain);
        let reads = files.0.lock().expect("reads").clone();
        assert!(!reads.iter().any(|path| path.contains("genus-field")));
        overlays.set_genus_enabled(scenic_core::ALL_GENERA);
        overlays.set_genus_plain(false);
        assert_ne!(draw(), plain);
    }

    #[test]
    fn plain_trees_take_the_canopy_keys_color() {
        assert_eq!(plain_tree_color(false), "#14b8a6");
        assert_eq!(plain_tree_color(true), "#4dada0");
    }

    #[test]
    fn the_legend_is_the_ranked_genera_then_other() {
        let manifest = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../shared/tree-cover-manifest.json"),
        )
        .expect("the manifest");
        let overlays = Overlays::new(
            Arc::new(Fixtures(Mutex::new(Vec::new()))),
            regions(),
            manifest,
        );
        let rows = overlays.genus_legend("nyc".to_owned());
        let names: Vec<_> = rows.iter().map(|row| row.common.as_str()).collect();
        assert_eq!(
            names,
            [
                "Oak",
                "London planetree",
                "Maple",
                "Honeylocust",
                "Linden",
                "Cherry",
                "Pear",
                "Zelkova",
                "Elm",
                "Ginkgo",
                "Pagoda tree",
                "Other / unmapped"
            ]
        );
        let ids: Vec<_> = rows.iter().map(|row| row.id).collect();
        assert_eq!(ids, (0..12).collect::<Vec<u8>>());
        assert_eq!(rows[0].color, "#d42a45");
        assert_eq!(rows[11].color, "#8ea889");
        assert!(overlays.genus_legend("la".to_owned()).is_empty());
    }

    #[test]
    fn bare_ground_reads_only_the_canopy() {
        let files = Arc::new(Fixtures(Mutex::new(Vec::new())));
        let overlays = Overlays::new(files.clone(), regions(), Vec::new());
        // A Staten Island tile whose canopy the fixture does not hold.
        assert_eq!(
            overlays.tile("genus".to_owned(), 14, 4813, 6170, false, 1),
            Ok(None)
        );
        let reads = files.0.lock().expect("reads");
        assert_eq!(*reads, ["tiles/canopy/14/4813/6170.webp"]);
    }
}
