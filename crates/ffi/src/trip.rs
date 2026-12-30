//! A planned trip as the lens screen shows it: its cards, the route source's features, the trip's
//! markers, a card's directions, live progress and its Google Maps link.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use scenic_core as engine;
use scenic_core::cards::{
    CardChip as Chip, CardRank, ChipKey, LinePart, SummaryOrder, card_chips, card_colors,
    card_line, card_shares, card_summary, summary_legs, summary_numbers,
};
use scenic_core::lens::{self, Available, Lens, effective_weights, factor_info, sheds_chip};
use scenic_core::nav_progress::nav_progress;
use scenic_core::route_drawing::{
    ROUTE_COLOR, RouteBand, RouteDrawing, RouteHit, build_drawing, feature_collection,
    route_features,
};
use scenic_core::{
    DirectionsOptions, Factor, Graph, LineColors, Maneuver, PassedPoi, PlannedRoute, PoiKind,
    PoiSet, PoiSource, RouteResult, Subway, Theme, build_directions, format_distance,
    format_duration, google_maps_transit_url, google_maps_walking_url, haversine_meters,
    passed_pois,
};
use serde_json::{Value, json};

use crate::city::CityRouter;
use crate::error::ScenicError;
use crate::overlays::RegionBounds;
use crate::records::{LatLng, Weights, Wind as WindRecord};

// As components/route-layer.svelte draws them.
const CONNECTOR_MIN_METERS: f64 = 15.0;
const ALT_ALPHA: f64 = 0.35;
// How near a landmark or artwork must come to be passed (web/components/shell-helpers.ts).
const LANDMARK_PASS_METERS: f64 = 40.0;
const ART_PASS_METERS: f64 = 40.0;

/// The sun switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Sun {
    /// Prefer sun.
    Sun,
    /// Prefer shade.
    Shade,
    /// Neither.
    Neutral,
}

/// The hills switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Hills {
    /// Hills don't matter.
    Any,
    /// Avoid steep ones.
    Some,
    /// Keep as flat as possible.
    None,
}

impl From<Sun> for lens::Sun {
    fn from(sun: Sun) -> Self {
        match sun {
            Sun::Sun => Self::Sun,
            Sun::Shade => Self::Shade,
            Sun::Neutral => Self::Neutral,
        }
    }
}

impl From<lens::Sun> for Sun {
    fn from(sun: lens::Sun) -> Self {
        match sun {
            lens::Sun::Sun => Self::Sun,
            lens::Sun::Shade => Self::Shade,
            lens::Sun::Neutral => Self::Neutral,
        }
    }
}

impl From<Hills> for lens::Hills {
    fn from(hills: Hills) -> Self {
        match hills {
            Hills::Any => Self::Any,
            Hills::Some => Self::Some,
            Hills::None => Self::None,
        }
    }
}

impl From<lens::Hills> for Hills {
    fn from(hills: lens::Hills) -> Self {
        match hills {
            lens::Hills::Any => Self::Any,
            lens::Hills::Some => Self::Some,
            lens::Hills::None => Self::None,
        }
    }
}

/// The walked-streets switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Familiar {
    /// Prefer streets walked before.
    Familiar,
    /// Prefer streets never walked.
    New,
    /// Neither.
    Neutral,
}

impl From<Familiar> for lens::Familiar {
    fn from(familiar: Familiar) -> Self {
        match familiar {
            Familiar::Familiar => Self::Familiar,
            Familiar::New => Self::New,
            Familiar::Neutral => Self::Neutral,
        }
    }
}

/// The lens switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct Toggles {
    /// Sun or shade.
    pub sun: Sun,
    /// How much hills matter.
    pub hills: Hills,
    /// Whether ferries count.
    pub ferries: bool,
    /// Walked streets; left out reads as neutral. It counts only where the router's walks are
    /// set and some street there reads as familiar.
    #[uniffi(default)]
    pub familiar: Option<Familiar>,
}

impl From<Toggles> for lens::Toggles {
    fn from(toggles: Toggles) -> Self {
        Self {
            sun: toggles.sun.into(),
            hills: toggles.hills.into(),
            ferries: toggles.ferries,
            familiar: toggles.familiar.map_or(lens::Familiar::Neutral, Into::into),
        }
    }
}

/// What a trip asks for.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TripRequest {
    /// Where the person asked to start.
    pub start: LatLng,
    /// Where they asked to go.
    pub dest: LatLng,
    /// The lens id.
    pub lens: String,
    /// The switches.
    pub toggles: Toggles,
    /// The departure; the core floors it to the minute and reads the region's wall clock.
    pub epoch_ms: i64,
    /// The pollen legend's switched-off trees.
    pub pollen_off: Vec<String>,
    /// Whether the map is dark, for the preview's line colors.
    #[uniffi(default = false)]
    pub dark: bool,
}

/// Hears a plan's first route as soon as it is found.
#[uniffi::export(with_foreign)]
pub trait PlanListener: Send + Sync {
    /// The full-weight route: its plain summary line, the `route` source's GeoJSON drawing it
    /// alone, and its bounding box.
    ///
    /// Called on the planning thread while the router is held: return quickly, and call nothing
    /// on the router from inside it but `cancel_plans`, or the call waits on itself forever.
    fn preview(&self, line: String, route_features: Vec<u8>, bounds: RegionBounds);
}

/// A train's bullet, colored for the theme.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LinePill {
    /// The bullet's text: the line's name, or "Train".
    pub text: String,
    /// The fill, "#rrggbb".
    pub color: String,
    /// The text color, "#rrggbb".
    pub text_color: String,
}

/// One leg a card names after its time and distance.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CardLeg {
    /// A run of trains: "9 min" and one pill per line.
    Rides {
        /// The run's minutes.
        minutes: String,
        /// The trains, in order.
        lines: Vec<LinePill>,
    },
    /// A boat: "12 min".
    Ferry {
        /// The crossing's minutes.
        minutes: String,
    },
}

/// One factor a card reports.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CardChip {
    /// A factor key, "sheds" or "unwalked"; names its glyph.
    pub key: String,
    /// The share, as a whole percent.
    pub percent: u32,
    /// Whether this card has the most of it (the least of a penalty), drawn bold.
    pub best: bool,
    /// What a screen reader says before the number.
    pub label: String,
    /// The factor's tint for the theme, "#rrggbb".
    pub color: String,
}

/// One route card.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RouteCard {
    /// "#rrggbb", by the lens's palette.
    pub color: String,
    /// "24 min".
    pub time: String,
    /// "1.2 mi" or "1.2 mi walk".
    pub distance: String,
    /// The trains and boats, in order.
    pub legs: Vec<CardLeg>,
    /// The whole line as plain text, for accessibility and the peek row.
    pub line: String,
    /// The factors it reports.
    pub chips: Vec<CardChip>,
    /// The route rides a train (the Google button's label and mode).
    pub rides: bool,
}

/// What a maneuver tells the walker to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ManeuverKind {
    /// The first walk, or the first after a ride.
    Start,
    /// Walking on without a turn.
    Continue,
    /// A turn onto a street.
    Turn,
    /// A street crossing.
    Cross,
    /// A footpath.
    Path,
    /// A boat.
    Ferry,
    /// Boarding a train and riding it.
    Transit,
    /// Standing on the pier or platform.
    Wait,
    /// Stepping into, out of, or off at a station.
    Station,
    /// The end of the route.
    Arrive,
    /// A landmark passed.
    Landmark,
    /// A piece of public art passed.
    Art,
}

impl From<engine::ManeuverKind> for ManeuverKind {
    fn from(kind: engine::ManeuverKind) -> Self {
        match kind {
            engine::ManeuverKind::Start => Self::Start,
            engine::ManeuverKind::Continue => Self::Continue,
            engine::ManeuverKind::Turn => Self::Turn,
            engine::ManeuverKind::Cross => Self::Cross,
            engine::ManeuverKind::Path => Self::Path,
            engine::ManeuverKind::Ferry => Self::Ferry,
            engine::ManeuverKind::Transit => Self::Transit,
            engine::ManeuverKind::Wait => Self::Wait,
            engine::ManeuverKind::Station => Self::Station,
            engine::ManeuverKind::Arrive => Self::Arrive,
            engine::ManeuverKind::Landmark => Self::Landmark,
            engine::ManeuverKind::Art => Self::Art,
        }
    }
}

/// Which way a turn goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Turn {
    /// Between 60 and 150 degrees to the left.
    Left,
    /// Between 60 and 150 degrees to the right.
    Right,
    /// Between 25 and 60 degrees to the left.
    SlightLeft,
    /// Between 25 and 60 degrees to the right.
    SlightRight,
    /// More than 150 degrees either way.
    Around,
}

impl From<engine::Turn> for Turn {
    fn from(turn: engine::Turn) -> Self {
        match turn {
            engine::Turn::Left => Self::Left,
            engine::Turn::Right => Self::Right,
            engine::Turn::SlightLeft => Self::SlightLeft,
            engine::Turn::SlightRight => Self::SlightRight,
            engine::Turn::Around => Self::Around,
        }
    }
}

/// What a station row does there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum StationAction {
    /// Walking in from the street.
    Enter,
    /// Walking out to the street.
    Exit,
    /// Stepping off a train.
    Alight,
    /// Stepping off a train to get straight onto another.
    Change,
}

impl From<engine::StationAction> for StationAction {
    fn from(action: engine::StationAction) -> Self {
        match action {
            engine::StationAction::Enter => Self::Enter,
            engine::StationAction::Exit => Self::Exit,
            engine::StationAction::Alight => Self::Alight,
            engine::StationAction::Change => Self::Change,
        }
    }
}

/// How a station's way in is climbed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Door {
    /// A stair.
    Stair,
    /// A lift.
    Elevator,
}

impl From<engine::Door> for Door {
    fn from(door: engine::Door) -> Self {
        match door {
            engine::Door::Stair => Self::Stair,
            engine::Door::Elevator => Self::Elevator,
        }
    }
}

/// One row of a card's directions.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct DirectionRow {
    /// What it tells the walker to do; names its glyph with `turn`, `station` and `door`.
    pub kind: ManeuverKind,
    /// Which way a turn goes.
    pub turn: Option<Turn>,
    /// What a station row does.
    pub station: Option<StationAction>,
    /// A station entry or exit's door.
    pub door: Option<Door>,
    /// The row's text.
    pub text: String,
    /// The trailing figure, already chosen and formatted: "0.2 mi", "4 min", or empty.
    pub figure: String,
    /// A ride row's line pill.
    pub pill: Option<LinePill>,
    /// Where it starts.
    pub at: LatLng,
}

/// Where a fix is along a card's route.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TripProgress {
    /// Rows up to this index are passed, except `next`.
    pub current: u32,
    /// The row to highlight.
    pub next: u32,
    /// The peek row's second part: "in 300 ft", or "after 3 stops · 6 min" on a ride.
    pub peek: String,
}

/// What a trip draws beside its route: the subway tracks and the points it may pass.
#[derive(Default)]
pub(crate) struct Extras {
    pub(crate) tracks: Option<Subway>,
    pub(crate) landmarks: Option<PoiSet>,
    pub(crate) art: Option<PoiSet>,
}

/// A planned trip: its cards and everything drawn or read from them.
#[derive(uniffi::Object)]
pub struct Trip {
    router: Arc<CityRouter>,
    graph: Arc<Graph>,
    extras: Arc<Extras>,
    lens: &'static Lens,
    weights: engine::Weights,
    clock: engine::LocalClock,
    start: engine::LatLng,
    dest: engine::LatLng,
    // The start as snapped to the street, where the plan read its wind, and that wind.
    wind_point: engine::LatLng,
    winds: Vec<Option<engine::Wind>>,
    routes: Vec<PlannedRoute>,
    transit_missing: bool,
    // Per theme, light then dark, since an unnamed ride wears the theme's subway blue.
    drawings: [OnceLock<Vec<RouteDrawing>>; 2],
    directions: Mutex<HashMap<u32, Arc<Vec<Maneuver>>>>,
}

fn theme(dark: bool) -> Theme {
    if dark { Theme::Dark } else { Theme::Light }
}

/// A path's bounding box.
pub(crate) fn bounds_of(lats: &[f64], lngs: &[f64]) -> RegionBounds {
    let fold = |values: &[f64], pick: fn(f64, f64) -> f64, start: f64| {
        values.iter().copied().fold(start, pick)
    };
    RegionBounds {
        south: fold(lats, f64::min, f64::INFINITY),
        west: fold(lngs, f64::min, f64::INFINITY),
        north: fold(lats, f64::max, f64::NEG_INFINITY),
        east: fold(lngs, f64::max, f64::NEG_INFINITY),
    }
}

/// The connector from the asked-for point to where the shown route ends, when they are apart.
pub(crate) fn connector(
    asked: engine::LatLng,
    result: &RouteResult,
) -> Option<(engine::LatLng, engine::LatLng)> {
    let snapped = result.dest.point;
    (haversine_meters(asked.lat, asked.lng, snapped.lat, snapped.lng) > CONNECTOR_MIN_METERS)
        .then_some((asked, snapped))
}

fn pill(
    colors: &mut LineColors,
    name: &str,
    color: &str,
    text_color: &str,
    theme: Theme,
) -> LinePill {
    LinePill {
        text: if name.is_empty() { "Train" } else { name }.to_owned(),
        color: colors.line(color, theme),
        text_color: colors.letter(color, text_color, theme),
    }
}

fn chip_face(key: ChipKey, theme: Theme) -> (String, String) {
    let factor_face = |factor: Factor| {
        let info = factor_info(factor);
        (info.label.clone(), info.tint.of(theme).to_owned())
    };
    match key {
        ChipKey::Sheds => {
            let sheds = sheds_chip();
            (sheds.label.clone(), sheds.tint.of(theme).to_owned())
        }
        ChipKey::Unwalked => (
            "On streets not in your history".to_owned(),
            factor_face(Factor::Familiar).1,
        ),
        ChipKey::Factor(Factor::Shelter) => {
            ("Rain exposure".to_owned(), factor_face(Factor::Shelter).1)
        }
        ChipKey::Factor(Factor::Familiar) => (
            "On streets in your history".to_owned(),
            factor_face(Factor::Familiar).1,
        ),
        ChipKey::Factor(factor) => factor_face(factor),
    }
}

fn card_chip(chip: &Chip, theme: Theme) -> CardChip {
    let (label, color) = chip_face(chip.key, theme);
    CardChip {
        key: chip.key.key().to_owned(),
        percent: u32::try_from(chip.percent).unwrap_or_default(),
        best: chip.best,
        label,
        color,
    }
}

fn point_feature(at: engine::LatLng, kind: &str, color: &str, label: &str, opacity: f64) -> Value {
    json!({
        "type": "Feature",
        "geometry": {"type": "Point", "coordinates": [at.lng, at.lat]},
        "properties": {"kind": kind, "color": color, "label": label, "opacity": opacity},
    })
}

impl Trip {
    #[allow(
        clippy::too_many_arguments,
        reason = "built in one place, by plan_trip"
    )]
    pub(crate) fn new(
        router: Arc<CityRouter>,
        graph: Arc<Graph>,
        extras: Arc<Extras>,
        lens: &'static Lens,
        weights: engine::Weights,
        clock: engine::LocalClock,
        (start, dest): (engine::LatLng, engine::LatLng),
        (wind_point, winds): (engine::LatLng, Vec<Option<engine::Wind>>),
        routes: Vec<PlannedRoute>,
        transit_missing: bool,
    ) -> Self {
        Self {
            router,
            graph,
            extras,
            lens,
            weights,
            clock,
            start,
            dest,
            wind_point,
            winds,
            routes,
            transit_missing,
            drawings: [OnceLock::new(), OnceLock::new()],
            directions: Mutex::new(HashMap::new()),
        }
    }

    fn route(&self, card: u32) -> Result<&RouteResult, ScenicError> {
        self.routes
            .get(card as usize)
            .map(|route| &route.result)
            .ok_or_else(|| ScenicError::Decode {
                reason: format!("no card {card} among {}", self.routes.len()),
            })
    }

    fn colors(&self) -> Vec<String> {
        let ranks: Vec<CardRank> = self
            .routes
            .iter()
            .map(|route| CardRank {
                scenic_score: route.scenic_score,
                color_factor: route.color_factor,
            })
            .collect();
        card_colors(self.lens, &ranks)
    }

    fn drawings(&self, theme: Theme) -> &[RouteDrawing] {
        let slot = usize::from(theme == Theme::Dark);
        self.drawings[slot].get_or_init(|| {
            self.routes
                .iter()
                .map(|route| {
                    build_drawing(
                        &self.graph,
                        &route.result,
                        self.extras.tracks.as_ref(),
                        theme,
                    )
                })
                .collect()
        })
    }

    fn maneuvers(&self, card: u32) -> Result<Arc<Vec<Maneuver>>, ScenicError> {
        let result = self.route(card)?;
        let mut kept = self
            .directions
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(maneuvers) = kept.get(&card) {
            Ok(Arc::clone(maneuvers))
        } else {
            let mut sources = Vec::new();
            if let Some(set) = &self.extras.landmarks {
                sources.push(PoiSource {
                    kind: PoiKind::Landmark,
                    set,
                    threshold_meters: LANDMARK_PASS_METERS,
                });
            }
            if let Some(set) = &self.extras.art {
                sources.push(PoiSource {
                    kind: PoiKind::Art,
                    set,
                    threshold_meters: ART_PASS_METERS,
                });
            }
            let passed: Vec<PassedPoi> = passed_pois(&self.graph, result, &sources);
            let maneuvers = Arc::new(build_directions(
                &self.graph,
                result,
                DirectionsOptions {
                    collapse_linear_crossings: true,
                    passed: &passed,
                },
            ));
            kept.insert(card, Arc::clone(&maneuvers));
            Ok(maneuvers)
        }
    }
}

#[uniffi::export]
impl Trip {
    /// Whether the lens rides trains but no subway timetable could be read, so the cards leave the
    /// subway out; the sheet warns above them and offers to plan again.
    pub fn transit_missing(&self) -> bool {
        self.transit_missing
    }

    /// The cards, best first, pills and tints for the theme; empty when nothing connects the ends.
    pub fn cards(&self, dark: bool) -> Vec<RouteCard> {
        let theme = theme(dark);
        let mut line_colors = LineColors::default();
        let shares: Vec<_> = self
            .routes
            .iter()
            .map(|route| card_shares(&route.result))
            .collect();
        let chips = card_chips(&self.weights, &shares);
        self.colors()
            .into_iter()
            .zip(&self.routes)
            .zip(chips)
            .map(|((color, route), chips)| {
                let summary = card_summary(&route.result);
                let mut numbers = summary_numbers(&summary, SummaryOrder::Time).into_iter();
                let mut text = || match numbers.next() {
                    Some(LinePart::Text(text)) => text,
                    _ => String::new(),
                };
                let (time, distance) = (text(), text());
                let legs = summary_legs(&summary)
                    .into_iter()
                    .filter_map(|part| match part {
                        LinePart::Rides { minutes, rides } => Some(CardLeg::Rides {
                            minutes,
                            lines: rides
                                .iter()
                                .map(|ride| {
                                    pill(
                                        &mut line_colors,
                                        &ride.short_name,
                                        &ride.color,
                                        &ride.text_color,
                                        theme,
                                    )
                                })
                                .collect(),
                        }),
                        LinePart::Ferry { minutes } => Some(CardLeg::Ferry { minutes }),
                        LinePart::Text(_) => None,
                    })
                    .collect();
                RouteCard {
                    color,
                    time,
                    distance,
                    legs,
                    line: card_line(&summary, SummaryOrder::Time),
                    chips: chips.iter().map(|chip| card_chip(chip, theme)).collect(),
                    rides: !route.result.rides.is_empty(),
                }
            })
            .collect()
    }

    /// The `route` source's GeoJSON: every card as a band (`chosen` alone when set), `highlighted`
    /// drawn as selected unless `pending`, the connector, and a tap line per alternative.
    pub fn route_features(
        &self,
        chosen: Option<u32>,
        highlighted: u32,
        pending: bool,
        dark: bool,
    ) -> Vec<u8> {
        let theme = theme(dark);
        let drawings = self.drawings(theme);
        let colors = self.colors();
        let lines: Vec<(usize, bool)> = (0..self.routes.len())
            .filter(|&index| chosen.is_none_or(|chosen| index == chosen as usize))
            .map(|index| (index, index == highlighted as usize && !pending))
            .collect();
        let mut ordered = lines.clone();
        ordered.sort_by_key(|&(_, selected)| selected);
        let bands: Vec<RouteBand> = ordered
            .iter()
            .map(|&(index, selected)| RouteBand {
                steps: &drawings[index].steps,
                color: colors[index].clone(),
                selected,
            })
            .collect();
        let hits: Vec<RouteHit> = lines
            .iter()
            .filter(|&&(_, selected)| !selected)
            .map(|&(index, _)| RouteHit {
                lats: &self.routes[index].result.lats,
                lngs: &self.routes[index].result.lngs,
                index,
                color: colors[index].clone(),
            })
            .collect();
        let connector = self
            .routes
            .get(highlighted as usize)
            .and_then(|route| connector(self.dest, &route.result));
        feature_collection(route_features(&bands, connector, &hits, theme))
    }

    /// The `trip-markers` features the trip owns: the card number badges (none once a card is
    /// chosen), and the highlighted route's station dots and change marks. Properties: kind
    /// ("badge", "station" or "change"), color, label and opacity.
    pub fn marker_features(&self, chosen: Option<u32>, highlighted: u32, dark: bool) -> Vec<u8> {
        let theme = theme(dark);
        let drawings = self.drawings(theme);
        let colors = self.colors();
        let mut features = Vec::new();
        if chosen.is_none() {
            for (index, drawing) in drawings.iter().enumerate() {
                if let Some(badge) = drawing.badge {
                    let opacity = if index == highlighted as usize {
                        1.0
                    } else {
                        ALT_ALPHA
                    };
                    let label = (index + 1).to_string();
                    features.push(point_feature(
                        badge,
                        "badge",
                        &colors[index],
                        &label,
                        opacity,
                    ));
                }
            }
        }
        if let Some(drawing) = drawings.get(highlighted as usize) {
            let mut line_colors = LineColors::default();
            for station in &drawing.stations {
                let color = line_colors.line(&station.color, theme);
                features.push(point_feature(station.at, "station", &color, "", 1.0));
            }
            for &change in &drawing.changes {
                features.push(point_feature(change, "change", "", "", 1.0));
            }
        }
        feature_collection(features)
    }

    /// Where the plan read its wind: the start as snapped to the street, as the web's
    /// `routedWindPoint` is, so `Overlays::route_winds` there tells whether a new forecast changed
    /// [`Self::winds`].
    pub fn wind_point(&self) -> LatLng {
        self.wind_point.into()
    }

    /// The wind the plan was made with, as `Overlays::route_winds` reads it; empty for a lens that
    /// prices no pollen.
    pub fn winds(&self) -> Vec<Option<WindRecord>> {
        self.winds.iter().map(|wind| wind.map(Into::into)).collect()
    }

    /// A card's bounding box, for framing.
    pub fn bounds(&self, card: u32) -> Result<RegionBounds, ScenicError> {
        let result = self.route(card)?;
        Ok(bounds_of(&result.lats, &result.lngs))
    }

    /// A card's turn list, crossings collapsed, with the landmarks and art it passes.
    pub fn directions(&self, card: u32, dark: bool) -> Result<Vec<DirectionRow>, ScenicError> {
        let theme = theme(dark);
        let mut line_colors = LineColors::default();
        Ok(self
            .maneuvers(card)?
            .iter()
            .map(|maneuver| DirectionRow {
                kind: maneuver.kind.into(),
                turn: maneuver.turn.map(Into::into),
                station: maneuver.station.map(Into::into),
                door: maneuver.door.map(Into::into),
                text: maneuver.text.clone(),
                figure: match maneuver.duration_seconds {
                    Some(seconds) => format_duration(seconds),
                    None if maneuver.length_meters > 0.0 => format_distance(maneuver.length_meters),
                    None => String::new(),
                },
                pill: maneuver.ride.as_ref().map(|ride| {
                    pill(
                        &mut line_colors,
                        &ride.short_name,
                        &ride.color,
                        &ride.text_color,
                        theme,
                    )
                }),
                at: maneuver.at.into(),
            })
            .collect())
    }

    /// Where a fix is along a card's route; None beyond 60 m of it.
    pub fn progress(&self, card: u32, at: LatLng) -> Result<Option<TripProgress>, ScenicError> {
        let result = self.route(card)?;
        let maneuvers = self.maneuvers(card)?;
        Ok(nav_progress(result, &maneuvers, at.into()).map(|progress| {
            let current = &maneuvers[progress.current_maneuver];
            let peek = if current.kind == engine::ManeuverKind::Transit {
                let stops = current.stops.unwrap_or(0);
                format!(
                    "after {stops} stop{} · {}",
                    if stops == 1 { "" } else { "s" },
                    format_duration(current.duration_seconds.unwrap_or(0.0))
                )
            } else {
                format!("in {}", format_distance(progress.distance_to_next_meters))
            };
            TripProgress {
                current: progress.current_maneuver as u32,
                next: progress.next_maneuver as u32,
                peek,
            }
        }))
    }

    /// The Google Maps link for a card; a walk runs the waypoint planner, a second or so.
    pub fn google_maps_url(&self, card: u32) -> Result<String, ScenicError> {
        let result = self.route(card)?;
        if result.rides.is_empty() {
            let plan = self
                .router
                .waypoints_for(&self.clock, &self.weights, &result.steps);
            Ok(google_maps_walking_url(
                self.start,
                self.dest,
                &plan.waypoints,
            ))
        } else {
            Ok(google_maps_transit_url(self.start, self.dest))
        }
    }
}

/// The weights a lens and its switches give a region that answers `factors`; for tests and
/// debugging, since plans take the lens id.
#[uniffi::export]
pub fn lens_weights(
    lens: String,
    toggles: Toggles,
    factors: Vec<String>,
) -> Result<Weights, ScenicError> {
    let lens = lens::lens_by_id(&lens).ok_or_else(|| ScenicError::Decode {
        reason: format!("no lens {lens}"),
    })?;
    let available: Available = factors
        .iter()
        .filter_map(|key| Factor::from_key(key))
        .collect::<BTreeSet<_>>();
    Ok(effective_weights(lens, toggles.into(), &available).into())
}

/// The preview's line and drawing for a route found before the plan finished.
pub(crate) fn preview_of(
    graph: &Graph,
    tracks: Option<&Subway>,
    result: &RouteResult,
    asked_dest: engine::LatLng,
    dark: bool,
) -> (String, Vec<u8>, RegionBounds) {
    let theme = theme(dark);
    let drawing = build_drawing(graph, result, tracks, theme);
    let band = RouteBand {
        steps: &drawing.steps,
        color: ROUTE_COLOR.to_owned(),
        selected: true,
    };
    let features = route_features(&[band], connector(asked_dest, result), &[], theme);
    (
        card_line(&card_summary(result), SummaryOrder::Time),
        feature_collection(features),
        bounds_of(&result.lats, &result.lngs),
    )
}

#[cfg(test)]
impl Trip {
    /// The planned routes, for the golden replay.
    pub(crate) fn results(&self) -> Vec<&RouteResult> {
        self.routes.iter().map(|route| &route.result).collect()
    }
}

#[cfg(test)]
mod tests;
