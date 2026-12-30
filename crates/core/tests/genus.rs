//! The genus wash against the web's own drawing of the same tiles in Chrome
//! (`shared/fixtures/genus/`, written by `web/scripts/golden-washes.ts`).

mod washes;

use scenic_core::{
    ALL_GENERA, CANOPY_MAX_NATIVE_ZOOM, Cut, GENUS_LAYERS, GENUS_MAX_NATIVE_ZOOM, Theme, TileId,
    canopy_ramp, chunks_around, decode_street_chunk, draw_genus, draw_wash, sidewalk_margin,
};
use washes::{Strays, check_wash_with_strays, fixture_dir, premultiplied, read_source};

// The largest difference allowed in any premultiplied channel, out of 255, as for the canopy.
const TOLERANCE: i32 = 2;

// Chrome multisamples the sidewalk mask at four points a pixel; the core samples at the same
// four, but at a line's edge a point can fall on the other side of a stroke outline that the GPU
// tessellates a hair differently. One flipped sample is a quarter of the line's alpha over the
// wash under it: 17 to 28 out of 255 on 0.2 to 0.5% of the pixels of the tiles with sidewalks.
const STRAYS: Strays = Strays {
    share: 0.006,
    tolerance: 32,
};

fn decoded(
    cut: &Cut,
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
    template: &str,
) -> Vec<Option<Vec<u8>>> {
    cut.sources()
        .into_iter()
        .map(|source| {
            let TileId { z, x, y } = source?;
            read(&template.replace("{z}/{x}/{y}", &format!("{z}/{x}/{y}")))
        })
        .collect()
}

#[test]
fn genus_matches_the_web() {
    check_wash_with_strays(
        &fixture_dir("genus"),
        TOLERANCE,
        STRAYS,
        |tile, read, theme, ratio| {
            let genus_cut = Cut::new(GENUS_MAX_NATIVE_ZOOM, tile.id);
            let layers: Vec<Vec<Option<Vec<u8>>>> = (0..GENUS_LAYERS)
                .map(|layer| {
                    decoded(
                        &genus_cut,
                        read,
                        &format!("tiles/genus-field/{layer}/{{z}}/{{x}}/{{y}}.webp"),
                    )
                })
                .collect();
            let layers: Vec<Vec<Option<&[u8]>>> = layers
                .iter()
                .map(|sources| sources.iter().map(Option::as_deref).collect())
                .collect();
            let canopy = decoded(
                &Cut::new(CANOPY_MAX_NATIVE_ZOOM, tile.id),
                read,
                "tiles/canopy/{z}/{x}/{y}.webp",
            );
            let canopy: Vec<Option<&[u8]>> = canopy.iter().map(Option::as_deref).collect();
            let chunks: Vec<_> = chunks_around(tile.id, sidewalk_margin(tile.id))
                .into_iter()
                .filter_map(|(x, y)| {
                    let bytes = read(&format!("streets/{x}/{y}.bin"))?;
                    Some(decode_street_chunk(&bytes).expect("a street chunk"))
                })
                .collect();
            let streets: Vec<_> = chunks.iter().flatten().collect();
            let plain = tile.variant.as_deref() == Some("plain");
            draw_genus(
                tile.id, &layers, &canopy, &streets, theme, ALL_GENERA, plain, ratio,
            )
            .expect("genus here")
        },
    );
}

#[test]
fn plain_without_sidewalks_is_the_canopy_wash() {
    let tile = TileId {
        z: 12,
        x: 1203,
        y: 1542,
    };
    let cut = Cut::new(CANOPY_MAX_NATIVE_ZOOM, tile);
    let read = |path: &str| read_source(&fixture_dir("genus"), path);
    let canopy = decoded(&cut, &read, "tiles/canopy/{z}/{x}/{y}.webp");
    let canopy: Vec<Option<&[u8]>> = canopy.iter().map(Option::as_deref).collect();
    for theme in [Theme::Light, Theme::Dark] {
        let plain = draw_genus(tile, &[], &canopy, &[], theme, 0, true, 1).expect("trees here");
        let wash = draw_wash(&cut, &canopy, &canopy_ramp(theme), 1).expect("canopy here");
        for (ours, theirs) in plain.as_chunks::<4>().0.iter().zip(wash.as_chunks::<4>().0) {
            let (ours, theirs) = (premultiplied(ours), premultiplied(theirs));
            assert!((0..4).all(|channel| (ours[channel] - theirs[channel]).abs() <= 1));
        }
    }
}
