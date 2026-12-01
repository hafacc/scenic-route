//! The wash tests' shared check: a wash drawn by the core against the web's drawing of the same
//! tiles in Chrome, which `web/scripts/golden-washes.ts` writes to `shared/fixtures/<wash>/`.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use scenic_core::{Theme, TileId, decode_webp};
use serde_json::Value;

/// One tile of a wash fixture, as `tiles.json` lists it.
pub struct FixtureTile {
    /// The map tile drawn.
    pub id: TileId,
    /// The region it lies in.
    pub region: String,
    /// The device pixel ratio it was drawn at: the tile is 256 times this on a side.
    pub ratio: u32,
    /// The name of the params it was drawn with in place of the wash's own, if any.
    pub variant: Option<String>,
    /// The data files, relative to the data root, that the web read to draw it.
    pub sources: Vec<String>,
    /// The web's `TileParams` the wash was drawn with.
    pub params: Value,
}

/// The folder `shared/fixtures/<wash>/`.
pub fn fixture_dir(wash: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../shared/fixtures")
        .join(wash)
}

/// A PNG's pixels as RGBA.
pub fn read_png(path: &Path) -> Vec<u8> {
    let decoder = png::Decoder::new(std::io::BufReader::new(
        fs::File::open(path).expect("a reference tile"),
    ));
    let mut reader = decoder.read_info().expect("a PNG");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a size")];
    let info = reader.next_frame(&mut pixels).expect("its pixels");
    assert_eq!(info.color_type, png::ColorType::Rgba);
    pixels.truncate(info.buffer_size());
    pixels
}

/// A straight RGBA pixel premultiplied by its alpha.
pub fn premultiplied(pixel: &[u8; 4]) -> [i32; 4] {
    let alpha = i32::from(pixel[3]);
    [
        (i32::from(pixel[0]) * alpha + 127) / 255,
        (i32::from(pixel[1]) * alpha + 127) / 255,
        (i32::from(pixel[2]) * alpha + 127) / 255,
        alpha,
    ]
}

/// A fixture's source file by its data path: a WebP decoded to RGBA, anything else as stored.
/// None when the web found no such file.
pub fn read_source(dir: &Path, path: &str) -> Option<Vec<u8>> {
    let bytes = fs::read(dir.join("sources").join(path)).ok()?;
    if path.ends_with(".webp") {
        Some(decode_webp(&bytes).expect("a value tile"))
    } else {
        Some(bytes)
    }
}

/// Draws every tile of the fixture in `dir` in each of its themes with `draw` (from the tile, a
/// reader of its decoded sources, the theme and the ratio to RGBA pixels) and checks every
/// premultiplied channel within `tolerance` of 255 of the web's, printing the worst difference and
/// the pixels over it per tile.
pub fn check_wash(
    dir: &Path,
    tolerance: i32,
    draw: impl Fn(&FixtureTile, &dyn Fn(&str) -> Option<Vec<u8>>, Theme, u32) -> Vec<u8>,
) {
    check_wash_with_strays(dir, tolerance, Strays::NONE, draw);
}

/// Pixels a wash may miss by more than its tolerance: at most `share` of each tile's pixels, each
/// within `tolerance`.
#[derive(Clone, Copy, Debug)]
pub struct Strays {
    /// The largest fraction of a tile's pixels allowed over the wash's tolerance.
    pub share: f64,
    /// The largest difference any of them may have.
    pub tolerance: i32,
}

impl Strays {
    /// No pixel over the tolerance.
    pub const NONE: Self = Self {
        share: 0.0,
        tolerance: 0,
    };
}

/// [`check_wash`] allowing a few `strays` over the tolerance, for a wash the web rasterizes in a
/// way the core reproduces only nearly, such as a multisampled line edge.
pub fn check_wash_with_strays(
    dir: &Path,
    tolerance: i32,
    strays: Strays,
    draw: impl Fn(&FixtureTile, &dyn Fn(&str) -> Option<Vec<u8>>, Theme, u32) -> Vec<u8>,
) {
    let index: Value =
        serde_json::from_slice(&fs::read(dir.join("tiles.json")).expect("tiles.json"))
            .expect("JSON");
    let themes: Vec<&str> = index["themes"]
        .as_array()
        .expect("themes")
        .iter()
        .map(|theme| theme.as_str().expect("a theme name"))
        .collect();
    let mut failures = Vec::new();
    for tile in index["tiles"].as_array().expect("tiles") {
        let number = |key: &str| u32::try_from(tile[key].as_u64().expect("a number")).expect("u32");
        let fixture = FixtureTile {
            id: TileId {
                z: number("z"),
                x: number("x"),
                y: number("y"),
            },
            region: tile["region"].as_str().expect("a region").to_owned(),
            ratio: number("ratio"),
            variant: tile["variant"]["name"].as_str().map(str::to_owned),
            sources: tile["sources"]
                .as_array()
                .expect("sources")
                .iter()
                .map(|path| path.as_str().expect("a path").to_owned())
                .collect(),
            params: index["params"].clone(),
        };
        let reader = |path: &str| read_source(dir, path);
        let TileId { z, x, y } = fixture.id;
        let suffix = fixture
            .variant
            .as_ref()
            .map_or_else(String::new, |variant| format!("-{variant}"));
        for &name in &themes {
            let theme = match name {
                "light" => Theme::Light,
                "dark" => Theme::Dark,
                other => panic!("no theme {other}"),
            };
            let drawn = draw(&fixture, &reader, theme, fixture.ratio);
            let reference = read_png(&dir.join(format!("{name}/{z}-{x}-{y}{suffix}.png")));
            assert_eq!(
                drawn.len(),
                reference.len(),
                "{name} {z}/{x}/{y}{suffix}: size"
            );
            let mut worst = 0;
            let mut over = 0;
            for (ours, theirs) in drawn
                .as_chunks::<4>()
                .0
                .iter()
                .zip(reference.as_chunks::<4>().0)
            {
                let (ours, theirs) = (premultiplied(ours), premultiplied(theirs));
                let gap = (0..4)
                    .map(|channel| (ours[channel] - theirs[channel]).abs())
                    .max()
                    .unwrap_or(0);
                worst = worst.max(gap);
                over += usize::from(gap > tolerance);
            }
            println!("{name} {z}/{x}/{y}{suffix}: worst {worst}, {over} pixels over {tolerance}");
            let allowed = (strays.share * (drawn.len() / 4) as f64).floor() as usize;
            let within = if over <= allowed {
                tolerance.max(strays.tolerance)
            } else {
                tolerance
            };
            if worst > within {
                failures.push(format!(
                    "{name} {z}/{x}/{y}{suffix}: {over} pixels over, worst {worst}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
