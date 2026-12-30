//! The lenses and the weights each gives a search: the web's `src/lenses/lenses.ts`, read from the
//! fixtures the web exports (`shared/fixtures/lenses.json` and `factors.json`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use serde::Deserialize;

use crate::cost::{Factor, Weights};
use crate::graph::Graph;
use crate::wash::Theme;

/// One lens: its colors, the overlays it shows and what it asks of a search.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Lens {
    /// The id links and settings use, such as `naturalist`.
    pub id: String,
    /// The name the lens bar shows.
    pub name: String,
    /// The accent, as "#rrggbb": its chip, its top card and its route.
    pub color: String,
    /// The colors its other cards take, in order.
    pub palette: Vec<String>,
    /// The overlays it shows.
    pub overlays: Vec<String>,
    /// Each factor it names, as a fraction of the factor's max.
    pub weights: BTreeMap<String, f64>,
    /// Whether its routes may pass under scaffolding.
    pub allow_sheds: bool,
    /// The factors a region must answer for the lens to be offered.
    pub needs: Vec<String>,
    /// Offered only while something it routes around is in flower.
    pub seasonal: bool,
}

/// A factor's face and scale, as the web's `FACTORS` lists them.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct FactorInfo {
    /// The weight key, such as `tree`.
    pub key: String,
    /// The control's label, such as "Prefer tree cover".
    pub label: String,
    /// The react-icons name of its glyph.
    pub icon: String,
    /// The weight at full strength.
    pub max: f64,
    /// Its map and standout-card color, "#rrggbb".
    pub color: String,
    /// Its chip's text color.
    pub tint: Tint,
    /// The overlay a region must offer for it, when one gates it.
    pub overlay: Option<String>,
    /// Whether a route card shows a chip for it.
    pub chip: bool,
}

/// A text color by day and by night.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Tint {
    /// By day, "#rrggbb".
    pub light: String,
    /// By night, "#rrggbb".
    pub dark: String,
}

impl Tint {
    /// The color for a theme.
    pub fn of(&self, theme: Theme) -> &str {
        match theme {
            Theme::Light => &self.light,
            Theme::Dark => &self.dark,
        }
    }
}

/// The scaffolding chip's face, borrowed from its gate.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ShedsChip {
    /// The react-icons name of its glyph.
    pub icon: String,
    /// What a screen reader says before its number.
    pub label: String,
    /// Its text color.
    pub tint: Tint,
}

#[derive(Deserialize)]
struct LensesFile {
    default: String,
    lenses: Vec<Lens>,
}

#[derive(Deserialize)]
struct FactorsFile {
    factors: Vec<FactorInfo>,
    sheds: ShedsChip,
}

struct Tables {
    default: String,
    lenses: Vec<Lens>,
    factors: Vec<FactorInfo>,
    sheds: ShedsChip,
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let lenses: LensesFile =
            serde_json::from_str(include_str!("../../../shared/fixtures/lenses.json"))
                .expect("shared/fixtures/lenses.json");
        let factors: FactorsFile =
            serde_json::from_str(include_str!("../../../shared/fixtures/factors.json"))
                .expect("shared/fixtures/factors.json");
        Tables {
            default: lenses.default,
            lenses: lenses.lenses,
            factors: factors.factors,
            sheds: factors.sheds,
        }
    })
}

/// Every lens, in the lens bar's order.
pub fn lenses() -> &'static [Lens] {
    &tables().lenses
}

/// The lens a stored or linked id names, or None.
pub fn lens_by_id(id: &str) -> Option<&'static Lens> {
    lenses().iter().find(|lens| lens.id == id)
}

/// The lens shown when none is chosen.
pub fn default_lens() -> &'static Lens {
    lens_by_id(&tables().default).expect("the default lens is listed")
}

/// Every factor, in the web's `FACTORS` order, which the card chips follow.
pub fn factor_infos() -> &'static [FactorInfo] {
    &tables().factors
}

/// A factor's face and scale.
pub fn factor_info(factor: Factor) -> &'static FactorInfo {
    factor_infos()
        .iter()
        .find(|info| info.key == factor.key())
        .expect("every factor is listed")
}

/// The scaffolding chip's face.
pub fn sheds_chip() -> &'static ShedsChip {
    &tables().sheds
}

/// The sun switch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sun {
    /// Walk in the sun.
    Sun,
    /// Walk in the shade.
    Shade,
    /// Sun and shade ignored.
    #[default]
    Neutral,
}

impl Sun {
    /// The link's word.
    pub fn word(self) -> &'static str {
        match self {
            Self::Sun => "sun",
            Self::Shade => "shade",
            Self::Neutral => "neutral",
        }
    }

    /// The switch a link's word names.
    pub fn from_word(word: &str) -> Option<Self> {
        [Self::Sun, Self::Shade, Self::Neutral]
            .into_iter()
            .find(|value| value.word() == word)
    }
}

/// The hills switch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hills {
    /// Hills ignored.
    #[default]
    Any,
    /// Fewer hills.
    Some,
    /// Avoid hills.
    None,
}

impl Hills {
    /// The link's word.
    pub fn word(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::Some => "some",
            Self::None => "none",
        }
    }

    /// The switch a link's word names.
    pub fn from_word(word: &str) -> Option<Self> {
        [Self::Any, Self::Some, Self::None]
            .into_iter()
            .find(|value| value.word() == word)
    }
}

/// The walked-streets switch, which only a device that remembers walks offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Familiar {
    /// Prefer streets walked before.
    Familiar,
    /// Prefer streets never walked.
    New,
    /// Ignored.
    #[default]
    Neutral,
}

/// The switches every lens shares, held fixed while alternatives are searched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Toggles {
    /// Sun or shade.
    pub sun: Sun,
    /// Hills.
    pub hills: Hills,
    /// Whether boats may be taken.
    pub ferries: bool,
    /// Walked streets.
    pub familiar: Familiar,
}

impl Default for Toggles {
    fn default() -> Self {
        Self {
            sun: Sun::Neutral,
            hills: Hills::Any,
            ferries: true,
            familiar: Familiar::Neutral,
        }
    }
}

// 2 is where the Potrero measurement first stops using a 12% block.
const SOME_HILLS: f64 = 2.0;

/// The factors a region answers.
pub type Available = BTreeSet<Factor>;

// Shelter is ungated since the core shelters under the canopy without sheds.
const UNGATED: [Factor; 4] = [
    Factor::Tree,
    Factor::Shade,
    Factor::Shelter,
    Factor::Highway,
];

fn all_factors() -> Available {
    Factor::BY_KEY.into_iter().collect()
}

/// What a loaded graph answers: the web's `graphFactors`, familiar and pollen left off (the
/// device's walks and the region's layer list answer those).
pub fn graph_factors(graph: &Graph) -> Available {
    let mut available = all_factors();
    for (factor, answered) in [
        (Factor::Landmark, graph.max_landmark() > 0.0),
        (Factor::Art, graph.max_art() > 0.0),
        (Factor::Historic, graph.max_historic() > 0.0),
        (Factor::Bridge, graph.max_bridge() > 0.0),
        (Factor::Industrial, graph.max_industrial() > 0.0),
        (Factor::Hill, graph.max_relief() > 0.0),
        (Factor::Commercial, graph.max_commercial() > 0.0),
        (Factor::Ferry, !graph.ferry_edges().is_empty()),
        (Factor::Transit, !graph.board_edges().is_empty()),
        (Factor::Familiar, false),
        (Factor::Pollen, false),
    ] {
        if !answered {
            available.remove(&factor);
        }
    }
    available
}

/// What a region answers before its graph loads, from its overlay list: the web's `cityFactors`.
pub fn city_factors(overlays: &[String]) -> Available {
    let mut available = all_factors();
    for info in factor_infos() {
        let Some(factor) = Factor::from_key(&info.key) else {
            continue;
        };
        if let Some(overlay) = &info.overlay
            && !UNGATED.contains(&factor)
            && !overlays.contains(overlay)
        {
            available.remove(&factor);
        }
    }
    available.remove(&Factor::Familiar);
    available
}

/// The weights a lens and its switches give a search over what the region answers: every factor
/// the lens is silent about is zero, the switches own sun, hills and walked streets, transit is
/// always allowed and crossings never are.
pub fn effective_weights(lens: &Lens, toggles: Toggles, available: &Available) -> Weights {
    let mut weights = Weights {
        allow_ferries: toggles.ferries,
        allow_transit: true,
        allow_sheds: lens.allow_sheds,
        allow_crossings: false,
        ..Weights::default()
    };
    for info in factor_infos() {
        let Some(factor) = Factor::from_key(&info.key) else {
            continue;
        };
        if available.contains(&factor) {
            weights.set(
                factor,
                lens.weights.get(&info.key).copied().unwrap_or(0.0) * info.max,
            );
        }
    }
    let max = |factor: Factor| factor_info(factor).max;
    if available.contains(&Factor::Shade) {
        weights.shade = match toggles.sun {
            Sun::Sun => max(Factor::Shade),
            Sun::Shade => -max(Factor::Shade),
            Sun::Neutral => 0.0,
        };
    }
    if available.contains(&Factor::Hill) {
        weights.hill = match toggles.hills {
            Hills::Any => 0.0,
            Hills::Some => SOME_HILLS,
            Hills::None => max(Factor::Hill),
        };
    }
    if available.contains(&Factor::Familiar) {
        weights.familiar = match toggles.familiar {
            Familiar::Familiar => max(Factor::Familiar),
            Familiar::New => -max(Factor::Familiar),
            Familiar::Neutral => 0.0,
        };
    }
    weights
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct Case {
        lens: String,
        city: String,
        toggles: BTreeMap<String, serde_json::Value>,
        weights: Weights,
    }

    #[derive(Deserialize)]
    struct Cases {
        #[serde(rename = "weightCases")]
        weight_cases: Vec<Case>,
    }

    fn city_overlays() -> BTreeMap<String, Vec<String>> {
        let cities: serde_json::Value =
            serde_json::from_str(include_str!("../../../shared/fixtures/cities.json"))
                .expect("cities.json");
        cities["cities"]
            .as_array()
            .expect("cities")
            .iter()
            .map(|city| {
                (
                    city["id"].as_str().expect("an id").to_owned(),
                    serde_json::from_value(city["overlays"].clone()).expect("overlays"),
                )
            })
            .collect()
    }

    fn toggles(values: &BTreeMap<String, serde_json::Value>) -> Toggles {
        let mut toggles = Toggles::default();
        for (key, value) in values {
            match (key.as_str(), value) {
                ("sun", serde_json::Value::String(word)) => {
                    toggles.sun = Sun::from_word(word).expect("a sun word");
                }
                ("hills", serde_json::Value::String(word)) => {
                    toggles.hills = Hills::from_word(word).expect("a hills word");
                }
                ("ferries", serde_json::Value::Bool(on)) => toggles.ferries = *on,
                other => panic!("an unknown switch {other:?}"),
            }
        }
        toggles
    }

    #[test]
    fn every_lens_weighs_every_region_as_the_web_does() {
        let cases: Cases =
            serde_json::from_str(include_str!("../../../shared/fixtures/lenses.json"))
                .expect("lenses.json");
        let overlays = city_overlays();
        assert!(!cases.weight_cases.is_empty());
        for case in cases.weight_cases {
            let lens = lens_by_id(&case.lens).expect("a lens");
            let available = city_factors(&overlays[&case.city]);
            assert_eq!(
                effective_weights(lens, toggles(&case.toggles), &available),
                case.weights,
                "{} in {} with {:?}",
                case.lens,
                case.city,
                case.toggles
            );
        }
    }

    #[test]
    fn the_region_list_matches_the_exported_factors() {
        let cities: serde_json::Value =
            serde_json::from_str(include_str!("../../../shared/fixtures/cities.json"))
                .expect("cities.json");
        for city in cities["cities"].as_array().expect("cities") {
            let overlays: Vec<String> =
                serde_json::from_value(city["overlays"].clone()).expect("overlays");
            let available = city_factors(&overlays);
            for (key, answered) in city["factors"].as_object().expect("factors") {
                let factor = Factor::from_key(key).expect("a factor");
                assert_eq!(
                    available.contains(&factor),
                    answered.as_bool().expect("a flag"),
                    "{key} in {}",
                    city["id"]
                );
            }
        }
    }

    #[test]
    fn the_lenses_are_the_web_s_in_order() {
        let ids: Vec<&str> = lenses().iter().map(|lens| lens.id.as_str()).collect();
        assert_eq!(
            ids,
            ["naturalist", "rain", "historic", "streetlife", "pollen"]
        );
        assert_eq!(default_lens().id, "naturalist");
        assert_eq!(factor_info(Factor::Tree).label, "Prefer tree cover");
        assert_eq!(sheds_chip().label, "Under scaffolding");
    }
}
