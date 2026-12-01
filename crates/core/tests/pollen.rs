//! The pollen wash against the web's own drawing of the same tiles in Chrome
//! (`shared/fixtures/pollen/` with a wind, `pollen-calm/` without, written by
//! `web/scripts/golden-washes.ts`).

mod washes;

use scenic_core::{POLLEN_LAYERS, POLLEN_SLOTS, PollenLook, Wind, draw_pollen, pollen_cut};
use serde_json::Value;
use washes::{check_wash, fixture_dir};

// The largest difference allowed in any premultiplied channel, out of 255.
const TOLERANCE: i32 = 2;

fn look(params: &Value) -> PollenLook {
    let list = |key: &str| -> Vec<f64> {
        params[key]
            .as_array()
            .expect("a list")
            .iter()
            .map(|value| value.as_f64().expect("a number"))
            .collect()
    };
    let levels: [f64; POLLEN_SLOTS] = list("levels").try_into().expect("twelve levels");
    let colors: [usize; POLLEN_SLOTS] = list("colors")
        .into_iter()
        .map(|color| color as usize)
        .collect::<Vec<_>>()
        .try_into()
        .expect("twelve colors");
    let wind = params["wind"].as_object().map(|wind| Wind {
        from_deg: wind["fromDeg"].as_f64().expect("a bearing"),
        speed: wind["speed"].as_f64().expect("a speed"),
    });
    PollenLook {
        levels,
        colors,
        wind,
    }
}

fn check(wash: &str) {
    check_wash(&fixture_dir(wash), TOLERANCE, |tile, read, theme, ratio| {
        let look = look(&tile.params);
        let cut = pollen_cut(tile.id);
        let layers = look.layers();
        let decoded: Vec<Vec<Option<Vec<u8>>>> = (0..POLLEN_LAYERS)
            .map(|layer| {
                if !layers.contains(&layer) {
                    return Vec::new();
                }
                cut.sources()
                    .into_iter()
                    .map(|source| {
                        let source = source?;
                        read(&format!(
                            "tiles/pollen-field/{layer}/{}/{}/{}.webp",
                            source.z, source.x, source.y
                        ))
                    })
                    .collect()
            })
            .collect();
        let sources: Vec<Vec<Option<&[u8]>>> = decoded
            .iter()
            .map(|tiles| tiles.iter().map(Option::as_deref).collect())
            .collect();
        draw_pollen(&cut, tile.id, &sources, &look, theme, ratio).expect("pollen")
    });
}

#[test]
fn pollen_leaned_by_the_wind_matches_the_web() {
    check("pollen");
}

#[test]
fn pollen_in_calm_air_matches_the_web() {
    check("pollen-calm");
}
