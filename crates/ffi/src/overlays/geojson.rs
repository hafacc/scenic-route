//! The GeoJSON overlays: named points, areas, ferries and the subway, each built from its region's
//! data file as the web builds the features it hands MapLibre, and the station bullets the
//! subway's station layers name.

use scenic_core::{
    PointOverlay, Subway, Theme, area_features, ferry_features, point_features, station_bullets,
    station_features, subway_line_features,
};

use super::Overlays;
use crate::error::ScenicError;

/// A route's name as set inside its bullet.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct BulletLabel {
    /// The one or two characters shown.
    pub text: String,
    /// The letters' color, `#rrggbb`.
    pub color: String,
    /// The font size in px at ratio 1.
    pub size: f64,
    /// The widest the text may be set, in px at ratio 1; wider text is squeezed horizontally.
    pub room: f64,
}

/// One route's bullet in a [`BulletImage`].
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Bullet {
    /// The bullet's center right of the image's center, in px at ratio 1.
    pub x: f64,
    /// The bullet's center below the image's center, in px at ratio 1.
    pub y: f64,
    /// A diamond (an express route) rather than a circle.
    pub diamond: bool,
    /// The fill, `#rrggbb`, already in the theme's colors.
    pub fill: String,
    /// The route name inside it, or `None` where the name is longer than two characters or empty.
    pub label: Option<BulletLabel>,
}

/// One block of route bullets, the image a station feature's `bullets` property names.
///
/// Drawn as `web/src/map/stations.ts` draws it, every length in px at ratio 1:
/// - The bitmap is `ceil(width * ratio)` by `ceil(height * ratio)` pixels, scaled by `ratio`, so
///   its center is at half the bitmap's size divided by `ratio`; register it under `id` with
///   that pixel ratio (`addImage(id, image, { pixelRatio: ratio })` on the web).
/// - Each bullet is centered at the image center plus (`x`, `y`): a circle of diameter
///   `bullet_diameter_px()` (16), or for a diamond the square of that diagonal turned 45 degrees
///   (top, right, bottom and left points `diameter / 2` from the center). Fill it with `fill`,
///   then stroke the same outline in white (`#ffffff`), `bullet_outline_px()` (1) wide, centered
///   on the edge.
/// - A label is set in the system sans-serif font at weight `bullet_font_weight()` (700) and
///   `label.size` px in `label.color`, centered horizontally and vertically on the bullet (the
///   canvas's `textAlign = "center"`, `textBaseline = "middle"`). Measure the text's advance at
///   that size; where it is wider than `label.room`, scale it horizontally by
///   `room / width` about the bullet's center, leaving its height.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct BulletImage {
    /// The id a station feature's `bullets` property names.
    pub id: String,
    /// The image's width in px at ratio 1: the block of bullets plus its outline.
    pub width: f64,
    /// The image's height in px at ratio 1.
    pub height: f64,
    /// Its bullets, in drawing order.
    pub bullets: Vec<Bullet>,
}

impl From<scenic_core::BulletImage> for BulletImage {
    fn from(image: scenic_core::BulletImage) -> Self {
        Self {
            id: image.id,
            width: image.width,
            height: image.height,
            bullets: image
                .bullets
                .into_iter()
                .map(|bullet| Bullet {
                    x: bullet.x,
                    y: bullet.y,
                    diamond: bullet.diamond,
                    fill: bullet.fill,
                    label: bullet.label.map(|label| BulletLabel {
                        text: label.text,
                        color: label.color,
                        size: label.size,
                        room: label.room,
                    }),
                })
                .collect(),
        }
    }
}

/// A bullet's diameter in px at ratio 1, a circle's or a diamond's diagonal.
#[uniffi::export]
pub fn bullet_diameter_px() -> f64 {
    scenic_core::BULLET_DIAMETER_PX
}

/// The width of the white outline stroked around every bullet, in px at ratio 1.
#[uniffi::export]
pub fn bullet_outline_px() -> f64 {
    scenic_core::BULLET_OUTLINE_PX
}

/// The font weight of a bullet's route name.
#[uniffi::export]
pub fn bullet_font_weight() -> u16 {
    scenic_core::BULLET_FONT_WEIGHT
}

impl Overlays {
    /// A GeoJSON source's FeatureCollection in `region`, or `None` for a source this file does not
    /// build or a region whose deploy has no data file for it.
    pub(super) fn geojson_features(
        &self,
        source: &str,
        region: &str,
    ) -> Result<Option<Vec<u8>>, ScenicError> {
        let point = |overlay: PointOverlay| {
            move |bytes: &[u8]| point_features(bytes, overlay).map_err(ScenicError::from)
        };
        let path = |dir: &str| format!("{dir}/{region}.bin");
        match source {
            "landmarks" => self.built(&path("landmarks"), point(PointOverlay::Landmarks)),
            "art" => self.built(&path("art"), point(PointOverlay::Art)),
            "legacy" => self.built(&path("legacy"), point(PointOverlay::Legacy)),
            "historic" => self.built(&path("historic"), |bytes| {
                area_features(bytes).map_err(ScenicError::from)
            }),
            "ferries" => self.built(&path("ferries"), |bytes| {
                ferry_features(bytes).map_err(ScenicError::from)
            }),
            "subway" => self.built(&path("subway"), |bytes| {
                Ok(subway_line_features(&Subway::decode(bytes)?))
            }),
            "subway-stations" => self.built(&path("subway"), |bytes| {
                Ok(station_features(region, &Subway::decode(bytes)?))
            }),
            "sheds" => self.sheds_features(region),
            _ => Ok(None),
        }
    }

    // The data file at `path` through `build`, or `None` where the deploy has none.
    fn built<T>(
        &self,
        path: &str,
        build: impl FnOnce(&[u8]) -> Result<T, ScenicError>,
    ) -> Result<Option<T>, ScenicError> {
        match self.files.read(path.to_owned())? {
            Some(bytes) => build(&bytes).map(Some),
            None => Ok(None),
        }
    }
}

#[uniffi::export]
impl Overlays {
    /// Every bullet image the `subway-stations` features of `region` name, each once, in the
    /// `dark` or light theme's colors; `None` where the region offers no subway or the deploy has
    /// no subway file. Register them all before showing the station layers, and redraw them on a
    /// theme change, as the web does; see `BulletImage` for how each is drawn.
    pub fn station_bullets(
        &self,
        region: String,
        dark: bool,
    ) -> Result<Option<Vec<BulletImage>>, ScenicError> {
        if !self.region_offers(&region, "subway") {
            return Ok(None);
        }
        let theme = if dark { Theme::Dark } else { Theme::Light };
        self.built(&format!("subway/{region}.bin"), |bytes| {
            Ok(station_bullets(&region, &Subway::decode(bytes)?, theme)
                .into_iter()
                .map(BulletImage::from)
                .collect())
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex, PoisonError};

    use super::super::tests::regions;
    use super::super::{DataFiles, fixture};
    use super::*;

    // The files under a directory, counting reads.
    struct Directory {
        root: PathBuf,
        reads: Mutex<usize>,
    }

    impl DataFiles for Directory {
        fn read(&self, path: String) -> Result<Option<Vec<u8>>, ScenicError> {
            *self.reads.lock().unwrap_or_else(PoisonError::into_inner) += 1;
            Ok(std::fs::read(self.root.join(path)).ok())
        }
    }

    fn overlays(root: PathBuf) -> (Arc<Directory>, Overlays) {
        let files = Arc::new(Directory {
            root,
            reads: Mutex::new(0),
        });
        (files.clone(), Overlays::new(files, regions(), Vec::new()))
    }

    #[test]
    fn no_file_is_no_features() {
        let (files, overlays) = overlays(fixture("nonesuch"));
        for source in ["landmarks", "subway", "subway-stations", "historic"] {
            assert_eq!(
                overlays.features(source.to_owned(), "nyc".to_owned()),
                Ok(None)
            );
        }
        assert_eq!(overlays.station_bullets("nyc".to_owned(), false), Ok(None));
        assert_eq!(*files.reads.lock().expect("reads"), 5);
        // St. Louis has no ferries, nowhere has anything: neither is read.
        assert_eq!(
            overlays.features("ferries".to_owned(), "stl".to_owned()),
            Ok(None)
        );
        assert_eq!(
            overlays.station_bullets("nowhere".to_owned(), true),
            Ok(None)
        );
        assert_eq!(*files.reads.lock().expect("reads"), 5);
    }

    #[test]
    fn a_bad_file_is_an_error() {
        let root = std::env::temp_dir().join(format!("scenic-geojson-{}", std::process::id()));
        std::fs::create_dir_all(root.join("subway")).expect("a directory");
        std::fs::write(root.join("subway/sf.bin"), b"SBWY").expect("a file");
        let (_, overlays) = overlays(root.clone());
        assert!(matches!(
            overlays.features("subway".to_owned(), "sf".to_owned()),
            Err(ScenicError::Decode { .. })
        ));
        std::fs::remove_dir_all(root).expect("cleaned up");
    }

    // The deploy's own data where this checkout has it (SCENIC_PUBLIC_DIR or web/public).
    #[test]
    fn the_real_data_builds() {
        let root = std::env::var_os("SCENIC_PUBLIC_DIR").map_or_else(
            || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../web/public"),
            PathBuf::from,
        );
        if !root.join("subway/sf.bin").exists() {
            eprintln!("skipped: no subway/sf.bin under {}", root.display());
            return;
        }
        let (_, overlays) = overlays(root);
        for source in ["landmarks", "art", "legacy", "ferries", "historic"] {
            let json = overlays
                .features(source.to_owned(), "sf".to_owned())
                .expect("built")
                .expect("SF offers every one");
            let value: serde_json::Value = serde_json::from_slice(&json).expect("JSON");
            assert!(
                !value["features"].as_array().expect("features").is_empty(),
                "{source}"
            );
        }
        let bullets = overlays
            .station_bullets("sf".to_owned(), true)
            .expect("drawn")
            .expect("SF has a subway");
        assert!(!bullets.is_empty());
    }
}
