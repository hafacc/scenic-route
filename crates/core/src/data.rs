//! Where an installed app finds the map's data: the deploy's unit map and the URLs it names.
//!
//! Every data file belongs to a unit, uploaded and versioned as one under `d/<hash>/` on the data
//! host (`web/src/data/units.ts`). The deploy publishes the map of unit hashes as the pointer
//! `live/data-<generation>.json`; an app reads the pointer for the generation it was built for.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::DecodeError;

/// The data generation this core reads: `shared/data-generation.json`.
pub const DATA_GENERATION: u32 = 1;

/// The data host, where the pointers live.
pub const DATA_HOST: &str = "https://data.scenic.hafa.cc/";

// Until a deploy writes the pointer, the live web shell's own unit map stands in. Delete this, and
// its entry in `data_index_urls`, once `live/data-<generation>.json` is published.
const SHELL_UNIT_MAP: &str = "https://scenic.hafa.cc/data.json";

/// The URLs to read the unit map from, in order: the first that answers is the one to use.
pub fn data_index_urls() -> Vec<String> {
    vec![
        format!("{DATA_HOST}live/data-{DATA_GENERATION}.json"),
        SHELL_UNIT_MAP.to_owned(),
    ]
}

/// A deploy's unit map: the pointer, or the web shell's `data.json`, which has the same two fields.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct DataIndex {
    /// The data host, ending in a slash.
    pub base: String,
    /// Each unit's content hash.
    pub units: BTreeMap<String, String>,
}

impl DataIndex {
    /// Reads a pointer or a `data.json`.
    pub fn parse(bytes: &[u8]) -> Result<Self, DecodeError> {
        let index: Self = serde_json::from_slice(bytes)
            .map_err(|error| DecodeError::Invalid(format!("unit map: {error}")))?;
        if index.base.ends_with('/') {
            Ok(index)
        } else {
            Err(DecodeError::Invalid(format!(
                "unit map: base {} does not end in a slash",
                index.base
            )))
        }
    }

    /// Where a data file is kept, `d/<hash>/<path>`; None when this deploy has no such unit.
    pub fn hashed_path(&self, path: &str) -> Option<String> {
        self.units
            .get(&unit_of(path))
            .map(|hash| format!("d/{hash}/{path}"))
    }

    /// A data file's URL; None when this deploy has no such unit.
    pub fn url(&self, path: &str) -> Option<String> {
        self.hashed_path(path)
            .map(|hashed| format!("{}{hashed}", self.base))
    }
}

// A shade pyramid tile or routing shade fraction's (city, bin) depth, else None.
fn is_shade_bin(parts: &[&str]) -> bool {
    let is_bin = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    match parts {
        ["tiles", "shade" | "tree-shade", _, bin, _, ..] => is_bin(bin),
        ["routing", "shade", _, file] => file.strip_suffix(".bin").is_some_and(is_bin),
        _ => false,
    }
}

/// The unit a data path belongs to: the web's `unitOf`.
pub fn unit_of(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    let nested = parts[0] == "tiles" || (parts[0] == "routing" && parts.get(1) == Some(&"pollen"));
    let depth = if is_shade_bin(&parts) {
        4
    } else if nested {
        3
    } else {
        2
    };
    parts[..depth.min(parts.len())].join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    // The cases of web/src/sw/policy.test.ts.
    #[test]
    fn units_match_the_web() {
        for (path, unit) in [
            ("routing/nyc.bin", "routing/nyc.bin"),
            ("routing/nyc.canopy.bin", "routing/nyc.canopy.bin"),
            ("routing/shade/nyc/12.bin", "routing/shade/nyc/12.bin"),
            ("routing/shade/nyc/bins.json", "routing/shade"),
            (
                "tiles/shade/nyc/12/16/19301/24650.webp",
                "tiles/shade/nyc/12",
            ),
            (
                "tiles/tree-shade/sf/7/14/2620/6333.webp",
                "tiles/tree-shade/sf/7",
            ),
            ("tiles/shade/nyc/buckets.json", "tiles/shade/nyc"),
            (
                "tiles/tree-cover/sf/12/655/1583.webp",
                "tiles/tree-cover/sf",
            ),
            ("tiles/canopy/14/4825/6162.webp", "tiles/canopy/14"),
            ("routing/pollen/nyc/3.bin.gz", "routing/pollen/nyc"),
            ("casters/5232/6162.bin", "casters/5232"),
        ] {
            assert_eq!(unit_of(path), unit, "{path}");
        }
    }

    #[test]
    fn urls_name_the_units_hash() {
        let index = DataIndex::parse(
            br#"{"base":"https://data.example/","units":{"tiles/canopy/15":"2afe"}}"#,
        )
        .expect("a unit map");
        assert_eq!(
            index.url("tiles/canopy/15/9651/12311.webp").as_deref(),
            Some("https://data.example/d/2afe/tiles/canopy/15/9651/12311.webp")
        );
        assert_eq!(index.url("tiles/canopy/16/1/1.webp"), None);
    }

    #[test]
    fn the_generation_is_shared() {
        let shared: serde_json::Value =
            serde_json::from_str(include_str!("../../../shared/data-generation.json"))
                .expect("shared/data-generation.json");
        assert_eq!(shared["generation"], DATA_GENERATION);
    }
}
