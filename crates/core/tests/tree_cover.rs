//! The tree cover pyramid against the web's own drawing of the same tiles in Chrome
//! (`shared/fixtures/tree-cover-<region>/`, written by `web/scripts/golden-washes.ts`).

mod washes;

use scenic_core::{Cut, TREE_COVER_MAX_NATIVE_ZOOM, draw_wash, tree_cover_ramp};
use washes::{check_wash, fixture_dir};

// The largest difference allowed in any premultiplied channel, out of 255.
const TOLERANCE: i32 = 2;

fn check(region: &str) {
    check_wash(
        &fixture_dir(&format!("tree-cover-{region}")),
        TOLERANCE,
        |tile, read, theme, ratio| {
            let cut = Cut::new(TREE_COVER_MAX_NATIVE_ZOOM, tile.id);
            let decoded: Vec<Option<Vec<u8>>> = cut
                .sources()
                .into_iter()
                .map(|source| {
                    let source = source?;
                    read(&format!(
                        "tiles/tree-cover/{region}/{}/{}/{}.webp",
                        source.z, source.x, source.y
                    ))
                })
                .collect();
            let sources: Vec<Option<&[u8]>> = decoded.iter().map(Option::as_deref).collect();
            draw_wash(&cut, &sources, &tree_cover_ramp(theme), ratio).expect("tree cover")
        },
    );
}

#[test]
fn new_york_tree_cover_matches_the_web() {
    check("nyc");
}

#[test]
fn san_francisco_tree_cover_matches_the_web() {
    check("sf");
}
