//! The canopy wash against the web's own drawing of the same tiles in Chrome
//! (`shared/fixtures/canopy/`, written by `web/scripts/golden-washes.ts`).

mod washes;

use scenic_core::{CANOPY_MAX_NATIVE_ZOOM, Cut, canopy_ramp, draw_wash};
use washes::{check_wash, fixture_dir, read_png};

// The largest difference allowed in any premultiplied channel, out of 255: the web resamples on
// the GPU, rounding between passes where the core keeps floats.
const TOLERANCE: i32 = 2;

#[test]
fn canopy_matches_the_web() {
    check_wash(
        &fixture_dir("canopy"),
        TOLERANCE,
        |tile, read, theme, ratio| {
            let cut = Cut::new(CANOPY_MAX_NATIVE_ZOOM, tile.id);
            let decoded: Vec<Option<Vec<u8>>> = cut
                .sources()
                .into_iter()
                .map(|source| {
                    let source = source?;
                    read(&format!(
                        "tiles/canopy/{}/{}/{}.webp",
                        source.z, source.x, source.y
                    ))
                })
                .collect();
            let sources: Vec<Option<&[u8]>> = decoded.iter().map(Option::as_deref).collect();
            draw_wash(&cut, &sources, &canopy_ramp(theme), ratio).expect("canopy")
        },
    );
}

#[test]
fn the_png_reads_back() {
    let pixels: Vec<u8> = (0..3 * 2 * 4).map(|byte| (byte * 11) as u8).collect();
    let path = std::env::temp_dir().join(format!("scenic-png-{}.png", std::process::id()));
    std::fs::write(&path, scenic_core::encode_png(3, 2, &pixels)).expect("a temporary file");
    let read = read_png(&path);
    std::fs::remove_file(&path).expect("removed");
    assert_eq!(read, pixels);
}
