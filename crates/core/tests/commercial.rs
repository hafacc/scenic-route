//! The commercial wash against the web's own drawing of the same tiles in Chrome
//! (`shared/fixtures/commercial/`, written by `web/scripts/golden-washes.ts`).

mod washes;

use scenic_core::{
    chunks_around, commercial_margin, commercial_segments, decode_street_chunk, draw_commercial,
};
use washes::{Strays, check_wash_with_strays, fixture_dir};

// The largest difference allowed in any premultiplied channel, out of 255.
const TOLERANCE: i32 = 2;

// As for the genus wash's sidewalks, a multisample point at a band's edge can land on the other
// side of the GPU's outline; the blur spreads the flipped quarter of a pixel, leaving 3 to 5 out
// of 255 on 0.08% of the pixels of the thinner, z14 band and none of the z16 one.
const STRAYS: Strays = Strays {
    share: 0.0015,
    tolerance: 6,
};

#[test]
fn commercial_matches_the_web() {
    check_wash_with_strays(
        &fixture_dir("commercial"),
        TOLERANCE,
        STRAYS,
        |tile, read, theme, ratio| {
            let mut segments = Vec::new();
            for (x, y) in chunks_around(tile.id, commercial_margin(tile.id)) {
                let Some(bytes) = read(&format!("streets/{x}/{y}.bin")) else {
                    continue;
                };
                let chunk = decode_street_chunk(&bytes).expect("a street chunk");
                let Some(signals) = read(&format!("commercial/{x}/{y}.bin")) else {
                    continue;
                };
                let gate = commercial_segments(&signals, chunk.len()).expect("signals");
                segments.extend(
                    chunk
                        .into_iter()
                        .zip(gate)
                        .filter_map(|(segment, open)| open.then_some(segment)),
                );
            }
            let borrowed: Vec<_> = segments.iter().collect();
            draw_commercial(tile.id, &borrowed, theme, ratio).expect("bands here")
        },
    );
}
