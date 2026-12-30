//! What a lens route card says: its summary line, its color and its chips (the web's
//! `src/lenses/cards.ts`). A card says what a route is, never how the planner found it.

use std::collections::BTreeMap;

use crate::cost::{Factor, Weights};
use crate::directions::{duration_minutes, format_distance, format_duration};
use crate::js::{js_integer, js_round};
use crate::lens::{Lens, factor_info, factor_infos};
use crate::search::{FerryLeg, RouteResult, TransitLeg};

/// The single-route slate, worn by the least scenic card.
pub const DIRECT_COLOR: &str = "#334155";

// For a ride with no timetable route.
const UNNAMED_COLOR: &str = "#334155";
const UNNAMED_TEXT_COLOR: &str = "#ffffff";
const UNNAMED_NAME: &str = "train";

/// One train ridden: its bullet and the ride alone, as its step in the directions shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct RideSummary {
    /// The bullet's text; empty for a ride the graph cannot name.
    pub short_name: String,
    /// The livery, "#rrggbb".
    pub color: String,
    /// The bullet's text color.
    pub text_color: String,
    /// The ride's seconds, the wait left to the total.
    pub seconds: f64,
}

/// One boat taken.
#[derive(Clone, Debug, PartialEq)]
pub struct FerrySummary {
    /// The crossing's seconds, the pier wait left to the total.
    pub seconds: f64,
    /// Trains ridden before it, which orders the two kinds of leg.
    pub rides_before: usize,
}

/// What a card's line is made from.
#[derive(Clone, Debug, PartialEq)]
pub struct CardSummary {
    /// The whole trip, waits included.
    pub travel_seconds: f64,
    /// Walking only.
    pub walk_meters: f64,
    /// The boats.
    pub ferries: Vec<FerrySummary>,
    /// The trains.
    pub rides: Vec<RideSummary>,
}

/// The trains a route rides.
pub fn ride_summaries(rides: &[TransitLeg]) -> Vec<RideSummary> {
    rides
        .iter()
        .map(|ride| RideSummary {
            short_name: ride
                .route
                .as_ref()
                .map(|route| route.short_name.clone())
                .unwrap_or_default(),
            color: ride
                .route
                .as_ref()
                .map_or(UNNAMED_COLOR, |route| route.color.as_str())
                .to_owned(),
            text_color: ride
                .route
                .as_ref()
                .map_or(UNNAMED_TEXT_COLOR, |route| route.text_color.as_str())
                .to_owned(),
            seconds: ride.ride_seconds,
        })
        .collect()
}

/// The boats a route takes.
pub fn ferry_summaries(ferries: &[FerryLeg]) -> Vec<FerrySummary> {
    ferries
        .iter()
        .map(|ferry| FerrySummary {
            seconds: ferry.crossing_seconds,
            rides_before: ferry.rides_before,
        })
        .collect()
}

/// A route's card summary.
pub fn card_summary(result: &RouteResult) -> CardSummary {
    CardSummary {
        travel_seconds: result.travel_seconds,
        walk_meters: result.walk_meters,
        ferries: ferry_summaries(&result.ferries),
        rides: ride_summaries(&result.rides),
    }
}

/// One part of a card's line.
#[derive(Clone, Debug, PartialEq)]
pub enum LinePart {
    /// Plain text: the time, or the distance.
    Text(String),
    /// A run of trains: "9 min" and their bullets.
    Rides {
        /// The run's minutes, "9 min".
        minutes: String,
        /// The trains, in order.
        rides: Vec<RideSummary>,
    },
    /// A boat: "12 min".
    Ferry {
        /// The crossing's minutes.
        minutes: String,
    },
}

/// Which figure a card's line leads with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SummaryOrder {
    /// Time first, as the lens cards do.
    #[default]
    Time,
    /// Distance first, as Explorer does.
    Distance,
}

fn ride_segment(rides: &[RideSummary]) -> Option<LinePart> {
    if rides.is_empty() {
        None
    } else {
        // Each ride rounded as its own step is, so the run is exactly the sum of those steps.
        let minutes: f64 = rides
            .iter()
            .map(|ride| duration_minutes(ride.seconds))
            .sum();
        Some(LinePart::Rides {
            minutes: format!("{} min", js_integer(minutes)),
            rides: rides.to_vec(),
        })
    }
}

// A run of trains is one part, and a boat between two trains splits them.
fn leg_parts(card: &CardSummary) -> Vec<LinePart> {
    let mut parts = Vec::new();
    let mut spelled = 0;
    for ferry in &card.ferries {
        let until = ferry.rides_before.clamp(spelled, card.rides.len());
        if let Some(before) = ride_segment(&card.rides[spelled.min(until)..until]) {
            parts.push(before);
        }
        spelled = ferry.rides_before;
        parts.push(LinePart::Ferry {
            minutes: format_duration(ferry.seconds),
        });
    }
    if let Some(after) = ride_segment(&card.rides[spelled.min(card.rides.len())..]) {
        parts.push(after);
    }
    parts
}

/// The time and distance parts; "walk" follows the distance only beside a ride or a boat.
pub fn summary_numbers(card: &CardSummary, order: SummaryOrder) -> Vec<LinePart> {
    let time = format_duration(card.travel_seconds);
    let walk = if leg_parts(card).is_empty() {
        ""
    } else {
        " walk"
    };
    let distance = format!("{}{walk}", format_distance(card.walk_meters));
    match order {
        SummaryOrder::Time => vec![LinePart::Text(time), LinePart::Text(distance)],
        SummaryOrder::Distance => vec![LinePart::Text(distance), LinePart::Text(time)],
    }
}

/// The legs, in trip order.
pub fn summary_legs(card: &CardSummary) -> Vec<LinePart> {
    leg_parts(card)
}

/// The whole line's parts: the numbers, then the legs.
pub fn summary_parts(card: &CardSummary, order: SummaryOrder) -> Vec<LinePart> {
    let mut parts = summary_numbers(card, order);
    parts.extend(summary_legs(card));
    parts
}

/// "A", "A then L", "A, C then L".
pub fn ride_names(rides: &[RideSummary]) -> String {
    let names: Vec<&str> = rides
        .iter()
        .map(|ride| {
            if ride.short_name.is_empty() {
                UNNAMED_NAME
            } else {
                ride.short_name.as_str()
            }
        })
        .collect();
    match names.split_last() {
        None => String::new(),
        Some((last, [])) => (*last).to_owned(),
        Some((last, rest)) => format!("{} then {last}", rest.join(", ")),
    }
}

/// The plain line: "24 min · 1.2 mi walk · 9 min on the A then L · 12 min by ferry".
pub fn card_line(card: &CardSummary, order: SummaryOrder) -> String {
    summary_parts(card, order)
        .into_iter()
        .map(|part| match part {
            LinePart::Text(text) => text,
            LinePart::Ferry { minutes } => format!("{minutes} by ferry"),
            LinePart::Rides { minutes, rides } => {
                format!("{minutes} on the {}", ride_names(&rides))
            }
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// What a card's color is chosen from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardRank {
    /// Its weighted seconds of scenery.
    pub scenic_score: f64,
    /// The factor it has markedly more of, if any.
    pub color_factor: Option<Factor>,
}

/// Each card's color: the most scenic wears the lens's, the least the slate, a standout its
/// factor's (unless that is the lens's own), the rest the lens's palette in order.
pub fn card_colors(lens: &Lens, cards: &[CardRank]) -> Vec<String> {
    let mut by_score: Vec<usize> = (0..cards.len()).collect();
    // Stable, as the web's sort is, so ties keep the cards' order.
    by_score.sort_by(|&left, &right| {
        cards[right]
            .scenic_score
            .partial_cmp(&cards[left].scenic_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let standouts: Vec<Option<String>> = cards
        .iter()
        .map(|card| {
            card.color_factor
                .map(|factor| factor_info(factor).color.clone())
                .filter(|color| *color != lens.color)
        })
        .collect();
    let mut used: Vec<String> = vec![lens.color.clone()];
    for standout in standouts.iter().flatten() {
        if !used.contains(standout) {
            used.push(standout.clone());
        }
    }
    let mut next = 0;
    (0..cards.len())
        .map(|index| {
            if Some(&index) == by_score.first() {
                lens.color.clone()
            } else if Some(&index) == by_score.last() {
                DIRECT_COLOR.to_owned()
            } else if let Some(standout) = &standouts[index] {
                standout.clone()
            } else {
                while next < lens.palette.len() && used.contains(&lens.palette[next]) {
                    next += 1;
                }
                let picked = lens
                    .palette
                    .get(next)
                    .cloned()
                    .unwrap_or_else(|| lens.color.clone());
                used.push(picked.clone());
                picked
            }
        })
        .collect()
}

/// What a chip counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChipKey {
    /// A factor's share of the trip's time.
    Factor(Factor),
    /// Time under scaffolding.
    Sheds,
    /// Time on streets this device never saw walked.
    Unwalked,
}

impl ChipKey {
    /// The key the web draws the chip by: a factor key, `sheds` or `unwalked`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Factor(factor) => factor.key(),
            Self::Sheds => "sheds",
            Self::Unwalked => "unwalked",
        }
    }
}

/// One chip: the number drawn and whether it is the best of the cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CardChip {
    /// What it counts.
    pub key: ChipKey,
    /// The number drawn, shelter already read as exposure.
    pub percent: i64,
    /// The best card for this chip.
    pub best: bool,
}

/// A card's shares of trip time, by factor key plus `sheds`.
pub type CardShares = BTreeMap<String, f64>;

/// A route's shares: the factor means, plus its walked-streets and scaffolding shares.
pub fn card_shares(result: &RouteResult) -> CardShares {
    let mut shares: CardShares = Factor::BY_KEY
        .into_iter()
        .filter_map(|factor| {
            result
                .factors
                .get(factor)
                .map(|share| (factor.key().to_owned(), share))
        })
        .collect();
    shares.insert(Factor::Familiar.key().to_owned(), result.familiar);
    shares.insert("sheds".to_owned(), result.sheds);
    shares
}

enum Shown {
    AsIs,
    Complement,
}

struct ChipRule {
    key: ChipKey,
    share: &'static str,
    // Whether a bigger drawn number is the better route.
    more: bool,
    shown: Shown,
    // Hidden rather than drawn, so a route with none of a thing doesn't wear a zero.
    hidden_at: i64,
}

impl ChipRule {
    fn shown(&self, percent: i64) -> i64 {
        match self.shown {
            Shown::AsIs => percent,
            Shown::Complement => 100 - percent,
        }
    }
}

// Every factor priced, in the factors' own order, then scaffolding when it was avoided.
fn chip_rules(weights: &Weights) -> Vec<ChipRule> {
    let mut rules = Vec::new();
    for info in factor_infos() {
        let Some(factor) = Factor::from_key(&info.key) else {
            continue;
        };
        let weight = weights.get(factor);
        if weight == 0.0 {
            continue;
        }
        if factor == Factor::Shelter {
            // Exposure, since in rain the question is time spent out in it.
            rules.push(ChipRule {
                key: ChipKey::Factor(factor),
                share: factor.key(),
                more: false,
                shown: Shown::Complement,
                hidden_at: 0,
            });
        } else if factor == Factor::Familiar {
            let walked = weight > 0.0;
            rules.push(ChipRule {
                key: if walked {
                    ChipKey::Factor(factor)
                } else {
                    ChipKey::Unwalked
                },
                share: factor.key(),
                more: true,
                shown: if walked {
                    Shown::AsIs
                } else {
                    Shown::Complement
                },
                hidden_at: if walked { 0 } else { 100 },
            });
        } else if info.chip {
            // A penalty, or the shade side of sun, is better the less of it the route has.
            rules.push(ChipRule {
                key: ChipKey::Factor(factor),
                share: factor.key(),
                more: !factor.is_penalty() && weight > 0.0,
                shown: Shown::AsIs,
                hidden_at: 0,
            });
        }
    }
    if !weights.allow_sheds {
        rules.push(ChipRule {
            key: ChipKey::Sheds,
            share: "sheds",
            more: false,
            shown: Shown::AsIs,
            hidden_at: 0,
        });
    }
    rules
}

/// A chip's number: a share of the trip's time, out of 100.
pub fn chip_percent(share: f64) -> i64 {
    js_round(share * 100.0) as i64
}

/// Each card's chips. Bold goes to every best card, unless the best draws nothing or every drawn
/// card ties.
pub fn card_chips(weights: &Weights, shares: &[CardShares]) -> Vec<Vec<CardChip>> {
    let rules = chip_rules(weights);
    let percents: Vec<Vec<i64>> = shares
        .iter()
        .map(|card| {
            rules
                .iter()
                .map(|rule| chip_percent(card.get(rule.share).copied().unwrap_or(0.0)))
                .collect()
        })
        .collect();
    let best_cards: Vec<Vec<usize>> = rules
        .iter()
        .enumerate()
        .map(|(column, rule)| {
            let shown: Vec<i64> = percents.iter().map(|row| rule.shown(row[column])).collect();
            let target = if rule.more {
                shown.iter().copied().max()
            } else {
                shown.iter().copied().min()
            };
            let hidden: Vec<bool> = percents
                .iter()
                .map(|row| row[column] == rule.hidden_at)
                .collect();
            let best: Vec<usize> = (0..shown.len())
                .filter(|&card| Some(shown[card]) == target)
                .collect();
            let drawn = hidden.iter().filter(|&&is_hidden| !is_hidden).count();
            let level = drawn > 1 && best.len() == drawn;
            if level || best.iter().any(|&card| hidden[card]) {
                Vec::new()
            } else {
                best
            }
        })
        .collect();
    percents
        .iter()
        .enumerate()
        .map(|(card, row)| {
            rules
                .iter()
                .enumerate()
                .filter(|(column, rule)| row[*column] != rule.hidden_at)
                .map(|(column, rule)| CardChip {
                    key: rule.key,
                    percent: rule.shown(row[column]),
                    best: best_cards[column].contains(&card),
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lens::{Available, Familiar, Hills, Sun, Toggles, effective_weights, lens_by_id};

    // The cases of web/src/lenses/cards.test.ts.
    const MILE: f64 = 1609.344;

    fn lens(id: &str) -> &'static Lens {
        lens_by_id(id).expect("a lens")
    }

    fn ride(short_name: &str, seconds: f64) -> RideSummary {
        RideSummary {
            short_name: short_name.to_owned(),
            color: "#0039a6".to_owned(),
            text_color: "#ffffff".to_owned(),
            seconds,
        }
    }

    fn boat(seconds: f64, rides_before: usize) -> FerrySummary {
        FerrySummary {
            seconds,
            rides_before,
        }
    }

    fn line(
        travel_seconds: f64,
        walk_meters: f64,
        ferries: Vec<FerrySummary>,
        rides: Vec<RideSummary>,
    ) -> String {
        card_line(
            &CardSummary {
                travel_seconds,
                walk_meters,
                ferries,
                rides,
            },
            SummaryOrder::Time,
        )
    }

    #[test]
    fn a_card_reads_as_its_time_distance_and_legs() {
        assert_eq!(
            line(38.0 * 60.0, 1.9 * MILE, vec![], vec![]),
            "38 min · 1.9 mi"
        );
        assert_eq!(line(150.0, 120.0, vec![], vec![]), "3 min · 400 ft");
        assert_eq!(
            line(47.0 * 60.0, 2.4 * MILE, vec![boat(14.0 * 60.0, 0)], vec![]),
            "47 min · 2.4 mi walk · 14 min by ferry"
        );
        assert_eq!(
            line(
                58.0 * 60.0,
                1.2 * MILE,
                vec![],
                vec![ride("A", 12.0 * 60.0)]
            ),
            "58 min · 1.2 mi walk · 12 min on the A"
        );
        assert_eq!(
            line(
                71.0 * 60.0,
                0.8 * MILE,
                vec![],
                vec![ride("A", 540.0), ride("L", 300.0)]
            ),
            "71 min · 0.8 mi walk · 14 min on the A then L"
        );
        assert_eq!(
            line(
                80.0 * 60.0,
                MILE,
                vec![],
                vec![ride("A", 60.0), ride("C", 60.0), ride("L", 60.0)]
            ),
            "80 min · 1.0 mi walk · 3 min on the A, C then L"
        );
        assert_eq!(
            line(
                62.0 * 60.0,
                MILE,
                vec![boat(840.0, 0)],
                vec![ride("A", 540.0)]
            ),
            "62 min · 1.0 mi walk · 14 min by ferry · 9 min on the A"
        );
        assert_eq!(
            line(
                62.0 * 60.0,
                MILE,
                vec![boat(840.0, 1)],
                vec![ride("A", 540.0)]
            ),
            "62 min · 1.0 mi walk · 9 min on the A · 14 min by ferry"
        );
        assert_eq!(
            line(
                80.0 * 60.0,
                MILE,
                vec![boat(840.0, 1)],
                vec![ride("A", 540.0), ride("L", 300.0)]
            ),
            "80 min · 1.0 mi walk · 9 min on the A · 14 min by ferry · 5 min on the L"
        );
        assert_eq!(
            line(
                20.0 * 60.0,
                MILE,
                vec![],
                vec![ride("A", 90.0), ride("L", 90.0)]
            ),
            "20 min · 1.0 mi walk · 4 min on the A then L"
        );
        assert_eq!(
            line(600.0, 400.0, vec![], vec![ride("", 120.0)]),
            "10 min · 0.2 mi walk · 2 min on the train"
        );
        assert_eq!(
            card_line(
                &CardSummary {
                    travel_seconds: 58.0 * 60.0,
                    walk_meters: 1.2 * MILE,
                    ferries: vec![],
                    rides: vec![ride("A", 720.0)],
                },
                SummaryOrder::Distance
            ),
            "1.2 mi walk · 58 min · 12 min on the A"
        );
    }

    fn plain(scenic_score: f64) -> CardRank {
        CardRank {
            scenic_score,
            color_factor: None,
        }
    }

    #[test]
    fn colors_run_from_the_lens_to_the_slate() {
        let historic = lens("historic");
        let naturalist = lens("naturalist");
        assert_eq!(
            card_colors(historic, &[plain(3.0)]),
            std::slice::from_ref(&historic.color)
        );
        assert_eq!(
            card_colors(historic, &[plain(1.0), plain(3.0)]),
            [DIRECT_COLOR.to_owned(), historic.color.clone()]
        );
        assert_eq!(
            card_colors(historic, &[plain(4.0), plain(3.0), plain(2.0), plain(1.0)]),
            [
                historic.color.clone(),
                historic.palette[1].clone(),
                historic.palette[2].clone(),
                DIRECT_COLOR.to_owned()
            ]
        );
        let art = CardRank {
            scenic_score: 3.0,
            color_factor: Some(Factor::Art),
        };
        assert_eq!(
            card_colors(historic, &[plain(4.0), art, plain(2.0), plain(1.0)]),
            [
                historic.color.clone(),
                "#2552aa".to_owned(),
                historic.palette[1].clone(),
                DIRECT_COLOR.to_owned()
            ]
        );
        let tree = CardRank {
            scenic_score: 2.0,
            color_factor: Some(Factor::Tree),
        };
        assert_eq!(
            card_colors(naturalist, &[plain(3.0), tree, plain(1.0)]),
            [
                naturalist.color.clone(),
                naturalist.palette[0].clone(),
                DIRECT_COLOR.to_owned()
            ]
        );
    }

    fn priced(lens_id: &str, toggles: Toggles, available: &Available) -> Weights {
        effective_weights(lens(lens_id), toggles, available)
    }

    fn all() -> Available {
        Factor::BY_KEY.into_iter().collect()
    }

    fn shares(pairs: &[(&str, f64)]) -> CardShares {
        pairs
            .iter()
            .map(|(key, share)| ((*key).to_owned(), *share))
            .collect()
    }

    fn keys(chips: &[Vec<CardChip>]) -> Vec<Vec<&'static str>> {
        chips
            .iter()
            .map(|card| card.iter().map(|chip| chip.key.key()).collect())
            .collect()
    }

    fn chip(key: ChipKey, percent: i64, best: bool) -> CardChip {
        CardChip { key, percent, best }
    }

    #[test]
    fn every_priced_factor_chips_in_order() {
        let everything: CardShares = Factor::BY_KEY
            .into_iter()
            .map(|factor| (factor.key().to_owned(), 0.3))
            .chain([("sheds".to_owned(), 0.3)])
            .collect();
        let defaults = Toggles::default();
        let chips = |lens_id: &str, toggles: Toggles, available: &Available| {
            keys(&card_chips(
                &priced(lens_id, toggles, available),
                std::slice::from_ref(&everything),
            ))
        };
        let mut no_walks = all();
        no_walks.remove(&Factor::Familiar);
        assert_eq!(
            chips("historic", defaults, &no_walks),
            [[
                "landmark",
                "art",
                "historic",
                "industrial",
                "bridge",
                "sheds"
            ]]
        );
        assert_eq!(
            chips("naturalist", defaults, &no_walks),
            [["tree", "highway", "industrial", "bridge", "sheds"]]
        );
        assert_eq!(chips("rain", defaults, &no_walks), [["shelter", "bridge"]]);
        let switched = Toggles {
            sun: Sun::Shade,
            hills: Hills::Some,
            familiar: Familiar::New,
            ..defaults
        };
        assert_eq!(
            chips("rain", switched, &all()),
            [["shade", "shelter", "hill", "bridge", "unwalked"]]
        );
        let mut without = no_walks.clone();
        without.remove(&Factor::Art);
        without.remove(&Factor::Hill);
        assert_eq!(
            chips(
                "historic",
                Toggles {
                    hills: Hills::None,
                    ..defaults
                },
                &without
            ),
            [["landmark", "historic", "industrial", "bridge", "sheds"]]
        );
    }

    #[test]
    fn the_best_card_is_bold_unless_all_tie_or_it_draws_nothing() {
        let tree = ChipKey::Factor(Factor::Tree);
        let mut available = all();
        available.remove(&Factor::Familiar);
        let naturalist = priced("naturalist", Toggles::default(), &available);
        assert_eq!(
            card_chips(
                &naturalist,
                &[shares(&[("tree", 0.004)]), shares(&[("tree", 0.006)])]
            ),
            [vec![], vec![chip(tree, 1, true)]]
        );
        assert_eq!(
            card_chips(
                &naturalist,
                &[
                    shares(&[("tree", 0.0)]),
                    shares(&[("tree", 0.37)]),
                    shares(&[("tree", 0.37)]),
                    shares(&[("tree", 0.2)])
                ]
            ),
            [
                vec![],
                vec![chip(tree, 37, true)],
                vec![chip(tree, 37, true)],
                vec![chip(tree, 20, false)]
            ]
        );
        let highway = ChipKey::Factor(Factor::Highway);
        let industrial = ChipKey::Factor(Factor::Industrial);
        assert_eq!(
            card_chips(
                &naturalist,
                &[
                    shares(&[("industrial", 0.2), ("highway", 0.04)]),
                    shares(&[("industrial", 0.05), ("highway", 0.0)])
                ]
            ),
            [
                vec![chip(highway, 4, false), chip(industrial, 20, false)],
                vec![chip(industrial, 5, true)]
            ]
        );
        assert_eq!(
            card_chips(
                &naturalist,
                &[
                    shares(&[("tree", 0.2), ("highway", 0.1)]),
                    shares(&[("tree", 0.2), ("highway", 0.0)]),
                    shares(&[("tree", 0.2), ("highway", 0.1)])
                ]
            ),
            [
                vec![chip(tree, 20, false), chip(highway, 10, false)],
                vec![chip(tree, 20, false)],
                vec![chip(tree, 20, false), chip(highway, 10, false)]
            ]
        );
        let sheds = [shares(&[("sheds", 0.02)]), shares(&[("sheds", 0.01)])];
        assert_eq!(
            card_chips(&naturalist, &sheds),
            [
                vec![chip(ChipKey::Sheds, 2, false)],
                vec![chip(ChipKey::Sheds, 1, true)]
            ]
        );
    }

    #[test]
    fn sun_shelter_and_walks_read_their_own_way() {
        let mut available = all();
        available.remove(&Factor::Familiar);
        let shade = ChipKey::Factor(Factor::Shade);
        let sun_shares = [shares(&[("shade", 0.3)]), shares(&[("shade", 0.6)])];
        let sunny = Toggles {
            sun: Sun::Sun,
            ..Toggles::default()
        };
        assert_eq!(
            card_chips(&priced("rain", sunny, &available), &sun_shares),
            [vec![chip(shade, 30, false)], vec![chip(shade, 60, true)]]
        );
        let shady = Toggles {
            sun: Sun::Shade,
            ..Toggles::default()
        };
        assert_eq!(
            card_chips(&priced("rain", shady, &available), &sun_shares),
            [vec![chip(shade, 30, true)], vec![chip(shade, 60, false)]]
        );
        let shelter = ChipKey::Factor(Factor::Shelter);
        assert_eq!(
            card_chips(
                &priced("rain", Toggles::default(), &available),
                &[
                    shares(&[("shelter", 0.0)]),
                    shares(&[("shelter", 0.31)]),
                    shares(&[("shelter", 0.91)])
                ]
            ),
            [
                vec![],
                vec![chip(shelter, 69, false)],
                vec![chip(shelter, 9, true)]
            ]
        );
        let walked = [
            shares(&[("familiar", 0.25)]),
            shares(&[("familiar", 0.8)]),
            shares(&[("familiar", 1.0)]),
        ];
        let new = Toggles {
            familiar: Familiar::New,
            ..Toggles::default()
        };
        let unwalked: Vec<Vec<CardChip>> = card_chips(&priced("rain", new, &all()), &walked)
            .into_iter()
            .map(|card| {
                card.into_iter()
                    .filter(|chip| chip.key == ChipKey::Unwalked)
                    .collect()
            })
            .collect();
        assert_eq!(
            unwalked,
            [
                vec![chip(ChipKey::Unwalked, 75, true)],
                vec![chip(ChipKey::Unwalked, 20, false)],
                vec![]
            ]
        );
    }
}
