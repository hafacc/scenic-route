//! The cost model: effective seconds per edge and the A* bounds; a port of web/src/routing/cost.ts.
//!
//! Cost is effective seconds. A* is admissible only while discount attributes stay below 1 and the
//! discount weights at or below 1; the float order of every product follows the TS, since the golden
//! routes compare edge sequences exactly.

use serde::Deserialize;

use crate::familiar::FamiliarField;
use crate::ferry::FerryTimetable;
use crate::graph::{EdgeKind, Graph};
use crate::pollen::PollenField;
use crate::shade::ShadeField;
use crate::sheds::ShedField;
use crate::transit::TransitTimetable;
use crate::walk::{WALK_METERS_PER_SECOND, edge_grade};

/// NYC DCP study: 50 timed walks lost about 3 s per crossing.
pub const CROSSING_SECONDS: f64 = 3.0;
/// A router-only price on the act of crossing, so a zigzag for the shady side never pays.
pub const CROSSING_AVOID_MULTIPLE: f64 = 10.0;
/// The ferry wait past which a boat is no route, unless the city sets its own.
pub const DEFAULT_MAX_FERRY_WAIT_SECONDS: f64 = 90.0 * 60.0;
/// Stairs, platform and doors, which the timetable's clock doesn't cover.
pub const BOARDING_SECONDS: f64 = 60.0;
/// A headway past half an hour is night service, where walking is the better answer.
pub const DEFAULT_MAX_TRANSIT_WAIT_SECONDS: f64 = 30.0 * 60.0;
/// At full ferry weight a crossing still costs this share of its duration.
pub const FERRY_FLOOR: f64 = 1e-3;
/// A tunnel's shelter: the byte ceiling, so no meter is ever free.
pub const TUNNEL_SHELTER: f64 = 254.0 / 255.0;
/// The per-meter penalty on a decked share when sheds are avoided.
pub const SHED_AVOID_PENALTY: f64 = 20.0;
// The penalty equals the weight at this grade; squared, so a steep wall costs more than a spread climb.
const HILL_REFERENCE_GRADE: f64 = 0.12;

/// The router's weights and switches for one search, as `RouteWeights` in the TS.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Weights {
    /// Tree cover discount.
    pub tree: f64,
    /// Ferry crossing discount.
    pub ferry: f64,
    /// Landmark discount.
    pub landmark: f64,
    /// Public-art discount.
    pub art: f64,
    /// Road and rail nuisance penalty.
    pub highway: f64,
    /// Hill penalty on absolute grade.
    pub hill: f64,
    /// Nice-commercial-frontage discount.
    pub commercial: f64,
    /// Industrial-frontage penalty.
    pub industrial: f64,
    /// Historic-district discount.
    pub historic: f64,
    /// Over-water bridge discount.
    pub bridge: f64,
    /// Signed sun preference in [-1, 1]; positive prefers sun.
    pub shade: f64,
    /// Preference for cover overhead in the rain.
    pub shelter: f64,
    /// Signed preference for streets this device saw walked.
    pub familiar: f64,
    /// Tree pollen penalty.
    pub pollen: f64,
    /// Penalty on riding a train.
    pub transit: f64,
    /// Whether boats may be taken.
    pub allow_ferries: bool,
    /// Whether trains may be boarded.
    pub allow_transit: bool,
    /// False routes around scaffolding at a large per-meter penalty.
    pub allow_sheds: bool,
    /// False prices every crossing far above its time.
    pub allow_crossings: bool,
}

/// A weighted routing factor: every numeric field of [`Weights`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Factor {
    /// Tree cover.
    Tree,
    /// Ferry crossings.
    Ferry,
    /// Landmarks.
    Landmark,
    /// Public art.
    Art,
    /// Road and rail nuisance.
    Highway,
    /// Hills.
    Hill,
    /// Nice commercial frontage.
    Commercial,
    /// Industrial frontage.
    Industrial,
    /// Historic districts.
    Historic,
    /// Bridges over water.
    Bridge,
    /// Sun and shade.
    Shade,
    /// Shelter from rain.
    Shelter,
    /// Streets this device saw walked.
    Familiar,
    /// Tree pollen.
    Pollen,
    /// Riding a train.
    Transit,
}

/// Factors that discount a meter (1 - w*attr), in the TS's `DISCOUNT_KEYS` order.
pub const DISCOUNT_FACTORS: [Factor; 9] = [
    Factor::Tree,
    Factor::Landmark,
    Factor::Art,
    Factor::Commercial,
    Factor::Historic,
    Factor::Bridge,
    Factor::Shade,
    Factor::Shelter,
    Factor::Familiar,
];

/// Factors that price what they touch (1 + w*attr), in the TS's `PENALTY_KEYS` order.
pub const PENALTY_FACTORS: [Factor; 5] = [
    Factor::Highway,
    Factor::Hill,
    Factor::Industrial,
    Factor::Pollen,
    Factor::Transit,
];

impl Factor {
    /// Every factor, sorted by its key as the TS sorts `Object.keys`.
    pub const BY_KEY: [Factor; 15] = [
        Factor::Art,
        Factor::Bridge,
        Factor::Commercial,
        Factor::Familiar,
        Factor::Ferry,
        Factor::Highway,
        Factor::Hill,
        Factor::Historic,
        Factor::Industrial,
        Factor::Landmark,
        Factor::Pollen,
        Factor::Shade,
        Factor::Shelter,
        Factor::Transit,
        Factor::Tree,
    ];

    /// The factor's key in the TS and the fixtures.
    pub fn key(self) -> &'static str {
        match self {
            Self::Tree => "tree",
            Self::Ferry => "ferry",
            Self::Landmark => "landmark",
            Self::Art => "art",
            Self::Highway => "highway",
            Self::Hill => "hill",
            Self::Commercial => "commercial",
            Self::Industrial => "industrial",
            Self::Historic => "historic",
            Self::Bridge => "bridge",
            Self::Shade => "shade",
            Self::Shelter => "shelter",
            Self::Familiar => "familiar",
            Self::Pollen => "pollen",
            Self::Transit => "transit",
        }
    }

    /// The factor with this key.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::BY_KEY.into_iter().find(|factor| factor.key() == key)
    }

    /// Whether this is a discount: tree, landmark, art, commercial, historic, bridge, shade, shelter or familiar.
    pub fn is_discount(self) -> bool {
        DISCOUNT_FACTORS.contains(&self)
    }

    /// Whether this is scenic: a discount or the ferry.
    pub fn is_scenic(self) -> bool {
        self.is_discount() || self == Self::Ferry
    }

    /// Whether this is a penalty: highway, hill, industrial, pollen or transit.
    pub fn is_penalty(self) -> bool {
        PENALTY_FACTORS.contains(&self)
    }
}

impl Weights {
    /// One factor's weight.
    pub fn get(&self, factor: Factor) -> f64 {
        match factor {
            Factor::Tree => self.tree,
            Factor::Ferry => self.ferry,
            Factor::Landmark => self.landmark,
            Factor::Art => self.art,
            Factor::Highway => self.highway,
            Factor::Hill => self.hill,
            Factor::Commercial => self.commercial,
            Factor::Industrial => self.industrial,
            Factor::Historic => self.historic,
            Factor::Bridge => self.bridge,
            Factor::Shade => self.shade,
            Factor::Shelter => self.shelter,
            Factor::Familiar => self.familiar,
            Factor::Pollen => self.pollen,
            Factor::Transit => self.transit,
        }
    }

    /// Sets one factor's weight.
    pub fn set(&mut self, factor: Factor, value: f64) {
        let slot = match factor {
            Factor::Tree => &mut self.tree,
            Factor::Ferry => &mut self.ferry,
            Factor::Landmark => &mut self.landmark,
            Factor::Art => &mut self.art,
            Factor::Highway => &mut self.highway,
            Factor::Hill => &mut self.hill,
            Factor::Commercial => &mut self.commercial,
            Factor::Industrial => &mut self.industrial,
            Factor::Historic => &mut self.historic,
            Factor::Bridge => &mut self.bridge,
            Factor::Shade => &mut self.shade,
            Factor::Shelter => &mut self.shelter,
            Factor::Familiar => &mut self.familiar,
            Factor::Pollen => &mut self.pollen,
            Factor::Transit => &mut self.transit,
        };
        *slot = value;
    }

    /// The four switches, in the TS's gate-then-internal order: sheds, ferries, crossings, transit.
    pub fn switches(&self) -> [bool; 4] {
        [
            self.allow_sheds,
            self.allow_ferries,
            self.allow_crossings,
            self.allow_transit,
        ]
    }
}

/// The time-dependent fields one departure is priced against, built by [`crate::Router::prepare`].
#[derive(Default)]
pub struct RouteFields {
    /// Deck coverage and rain interception; None when no weight reads them.
    pub sheds: Option<ShedField>,
    /// The day's sailings; None leaves ferries at the graph's baked figure.
    pub ferries: Option<FerryTimetable>,
    /// The day's trains; None makes every board edge cost infinity.
    pub transit: Option<TransitTimetable>,
    /// The day's pollen charge; None while the weight is 0 or nothing flowers.
    pub pollen: Option<PollenField>,
    /// The departure's sun and shade; None while the weight is 0 or the sun stays down.
    pub shade: Option<ShadeField>,
    /// This device's walk familiarity; None with no history.
    pub familiar: Option<FamiliarField>,
    /// The city's cap on a pier wait.
    pub max_ferry_wait_seconds: f64,
    /// The city's cap on a platform wait.
    pub max_transit_wait_seconds: f64,
}

/// A graph and the fields of one departure, which every cost function reads together.
#[derive(Clone, Copy)]
pub struct Network<'a> {
    /// The routing graph.
    pub graph: &'a Graph,
    /// The departure's fields.
    pub fields: &'a RouteFields,
}

/// Seconds, raw for the ETA and effective for the search.
#[derive(Clone, Copy, Debug, Default)]
pub struct EdgeSeconds {
    /// What the search minimizes.
    pub effective: f64,
    /// What the clock advances by.
    pub raw: f64,
}

#[inline]
fn byte_share(byte: u8) -> f64 {
    f64::from(byte) / 255.0
}

/// Whether leaving `from_node` walks the edge in its stored a to b direction.
#[inline]
pub fn edge_forward(graph: &Graph, edge: usize, from_node: usize) -> bool {
    from_node != graph.node_b(edge)
}

/// The grade share, clamped at 1 for the route's summary; the cost runs past it.
pub fn hill_fraction_of(graph: &Graph, edge: usize) -> f64 {
    1_f64.min(edge_grade(graph, edge) / HILL_REFERENCE_GRADE)
}

/// The grade share squared, unclamped above the reference.
pub fn hill_price_of(graph: &Graph, edge: usize) -> f64 {
    let grade_share = edge_grade(graph, edge) / HILL_REFERENCE_GRADE;
    grade_share * grade_share
}

impl Network<'_> {
    /// The decked share of an edge; 0 with no shed field.
    #[inline]
    pub fn shed(&self, edge: usize) -> f64 {
        self.fields
            .sheds
            .as_ref()
            .map_or(0.0, |sheds| sheds.coverage(edge))
    }

    /// Deck and crown coverage, assumed independent; a tunnel is the byte ceiling.
    #[inline]
    pub fn shelter_attr(&self, edge: usize, shed: f64) -> f64 {
        if self.graph.has_tunnels() && self.graph.is_tunnel(edge) {
            TUNNEL_SHELTER
        } else if let Some(sheds) = &self.fields.sheds {
            let canopy =
                sheds.rain_tau() * byte_share(self.graph.direct_canopy(edge)) * (1.0 - shed);
            shed + canopy
        } else {
            0.0
        }
    }

    /// The greatest shelter attribute, which stays under 1 so the shelter floor stays positive.
    pub fn max_shelter(&self) -> f64 {
        let tunnel = if self.graph.has_tunnels() {
            TUNNEL_SHELTER
        } else {
            0.0
        };
        match &self.fields.sheds {
            None => tunnel,
            Some(sheds) => {
                let max_coverage = sheds.max_coverage();
                let decked = max_coverage
                    + sheds.rain_tau() * self.graph.max_direct_canopy() * (1.0 - max_coverage);
                tunnel.max(decked)
            }
        }
    }

    /// The share of an edge a deck shades at that point of the walk; 0 with no shed field.
    #[inline]
    pub fn shed_shade(&self, edge: usize, elapsed_seconds: f64) -> f64 {
        self.fields
            .sheds
            .as_ref()
            .map_or(0.0, |sheds| sheds.shade(edge, elapsed_seconds))
    }

    /// Signed sun exposure: a deck's share reads fully shaded, mixed by length; a tunnel is shaded.
    #[inline]
    pub fn shade_attr(&self, edge: usize, elapsed_seconds: f64, shed: f64) -> f64 {
        match &self.fields.shade {
            None => 0.0,
            Some(shade) if self.graph.has_tunnels() && self.graph.is_tunnel(edge) => {
                -shade.intensity_at(elapsed_seconds)
            }
            Some(shade) if shed == 0.0 => shade.attr_at(edge, elapsed_seconds),
            Some(shade) => {
                shade.attr_at(edge, elapsed_seconds) * (1.0 - shed)
                    - shed * shade.intensity_at(elapsed_seconds)
            }
        }
    }

    /// The pollen attribute for the hour the walk reaches the edge; 0 with no field.
    #[inline]
    pub fn pollen_attr(&self, edge: usize, elapsed_seconds: f64) -> f64 {
        self.fields
            .pollen
            .as_ref()
            .map_or(0.0, |field| field.attr_at(edge, elapsed_seconds))
    }

    /// The familiarity discount attribute; 0 with no history.
    #[inline]
    pub fn familiar_attr(&self, edge: usize) -> f64 {
        self.fields
            .familiar
            .as_ref()
            .map_or(0.0, |field| field.attr(edge))
    }

    /// The familiarity byte's share, 0..1; 0 with no history.
    #[inline]
    pub fn familiar_share(&self, edge: usize) -> f64 {
        self.fields
            .familiar
            .as_ref()
            .map_or(0.0, |field| f64::from(field.byte(edge)) / 255.0)
    }

    /// The product of every factor's per-meter multiplier on an edge, `elapsed_seconds` into the walk.
    #[inline]
    pub fn edge_multiplier(&self, edge: usize, weights: &Weights, elapsed_seconds: f64) -> f64 {
        let graph = self.graph;
        let shed = self.shed(edge);
        // A deck shelters all it covers but shades only what its depth covers.
        let shaded = self.shed_shade(edge, elapsed_seconds);
        let tree = 1.0 - weights.tree * byte_share(graph.cover(edge));
        let landmark = 1.0 - weights.landmark * byte_share(graph.landmark(edge));
        let art = 1.0 - weights.art * byte_share(graph.art(edge));
        let highway = 1.0 + weights.highway * byte_share(graph.highway(edge));
        let hill = 1.0 + weights.hill * hill_price_of(graph, edge);
        let commercial = 1.0 - weights.commercial * byte_share(graph.commercial(edge));
        let industrial = 1.0 + weights.industrial * byte_share(graph.industrial(edge));
        let historic = 1.0 - weights.historic * byte_share(graph.historic(edge));
        let bridge = 1.0 - weights.bridge * byte_share(graph.bridge(edge));
        let shade = 1.0 - weights.shade * self.shade_attr(edge, elapsed_seconds, shaded);
        let shelter = 1.0 - weights.shelter * self.shelter_attr(edge, shed);
        let familiar = 1.0 - weights.familiar * self.familiar_attr(edge);
        let pollen = 1.0 + weights.pollen * self.pollen_attr(edge, elapsed_seconds);
        let scenic = tree
            * landmark
            * art
            * highway
            * hill
            * commercial
            * industrial
            * historic
            * bridge
            * shade
            * shelter
            * familiar
            * pollen;
        if weights.allow_sheds {
            scenic
        } else {
            // Per meter, and the decked share pays the full penalty however sure the placement is.
            scenic * (1.0 - shed) + shed + SHED_AVOID_PENALTY * shed
        }
    }

    /// The greatest attribute of a discount factor, the A* clip floor's input; 0 for a penalty.
    pub fn discount_max(&self, factor: Factor) -> f64 {
        let graph = self.graph;
        match factor {
            Factor::Tree => graph.max_cover(),
            Factor::Landmark => graph.max_landmark(),
            Factor::Art => graph.max_art(),
            Factor::Commercial => graph.max_commercial(),
            Factor::Historic => graph.max_historic(),
            Factor::Bridge => graph.max_bridge(),
            Factor::Shade => self.fields.shade.as_ref().map_or(0.0, ShadeField::max_abs),
            Factor::Shelter => self.max_shelter(),
            Factor::Familiar => self
                .fields
                .familiar
                .as_ref()
                .map_or(0.0, FamiliarField::max_attr),
            _ => 0.0,
        }
    }

    /// A possibly loose lower bound on every edge's multiplier, so the A* heuristic never overestimates.
    pub fn min_multiplier(&self, weights: &Weights) -> f64 {
        let mut product = 1.0;
        for factor in DISCOUNT_FACTORS {
            let weight = weights.get(factor);
            // Only shade's attribute is signed; elsewhere a negative weight is a penalty.
            let discount = if factor == Factor::Shade {
                weight.abs()
            } else {
                weight.max(0.0)
            };
            product *= 1.0 - discount * self.discount_max(factor);
        }
        product
    }

    /// The crossing wait, charged only where a crossing starts, not between carriageways.
    #[inline]
    pub fn crossing_wait(&self, edge: usize, from_node: usize) -> f64 {
        if self.graph.kind(edge) == EdgeKind::Crossing && !self.graph.node_mid_roadway(from_node) {
            CROSSING_SECONDS
        } else {
            0.0
        }
    }

    /// The pier wait and the crossing; an infinite wait after the last boat.
    pub fn ferry_seconds(&self, edge: usize, from_node: usize, elapsed_seconds: f64) -> (f64, f64) {
        match &self.fields.ferries {
            Some(ferries) if ferries.covers(edge) => {
                // Tested as the TS does, so a NaN clock (after an unreachable step) still boards.
                match ferries.board(edge, from_node, elapsed_seconds) {
                    Some(sailing) if sailing.wait > self.fields.max_ferry_wait_seconds => {
                        (f64::INFINITY, 0.0)
                    }
                    Some(sailing) => (sailing.wait, sailing.crossing),
                    None => (f64::INFINITY, 0.0),
                }
            }
            _ => (0.0, self.graph.duration_seconds(edge)),
        }
    }

    /// The platform wait plus boarding; infinite with no timetable, past the cap or after the last train.
    pub fn board_seconds(&self, edge: usize, elapsed_seconds: f64) -> f64 {
        let Some(transit) = &self.fields.transit else {
            return f64::INFINITY;
        };
        let Some(lane) = self
            .graph
            .lane_of(edge)
            .filter(|&lane| transit.covers(lane))
        else {
            return f64::INFINITY;
        };
        let departure = self
            .graph
            .stop_index_of(edge)
            .and_then(|stop| transit.board(lane, stop, elapsed_seconds));
        match departure {
            Some(departure) if departure.wait > self.fields.max_transit_wait_seconds => {
                f64::INFINITY
            }
            Some(departure) => departure.wait + BOARDING_SECONDS,
            None => f64::INFINITY,
        }
    }

    /// Edges are stored undirected; this refuses backwards rides, boarding via an alight and wrong-way doors.
    #[inline]
    pub fn transit_forward(&self, edge: usize, from_node: usize) -> bool {
        let graph = self.graph;
        let node_a = graph.node_a(edge);
        match graph.kind(edge) {
            EdgeKind::Board | EdgeKind::Ride => from_node == node_a,
            EdgeKind::Access => {
                let flags = graph.flags(edge);
                if graph.node_platform(node_a) || flags & crate::graph::EXIT_ONLY_FLAG != 0 {
                    from_node == node_a
                } else if flags & crate::graph::ENTRY_ONLY_FLAG != 0 {
                    from_node != node_a
                } else {
                    true
                }
            }
            _ => true,
        }
    }

    /// The ETA unit: the reported trip time sums it.
    pub fn raw_seconds(&self, edge: usize, from_node: usize, elapsed_seconds: f64) -> f64 {
        match self.graph.kind(edge) {
            EdgeKind::Ferry => {
                let (wait, crossing) = self.ferry_seconds(edge, from_node, elapsed_seconds);
                wait + crossing
            }
            EdgeKind::Board => self.board_seconds(edge, elapsed_seconds),
            EdgeKind::Ride | EdgeKind::Access => self.graph.duration_seconds(edge),
            _ => {
                self.graph
                    .walk_seconds(edge, edge_forward(self.graph, edge, from_node))
                    + self.crossing_wait(edge, from_node)
            }
        }
    }

    /// Effective seconds alone, as `effSeconds` in the TS.
    pub fn eff_seconds(
        &self,
        edge: usize,
        weights: &Weights,
        elapsed_seconds: f64,
        from_node: usize,
    ) -> f64 {
        self.edge_seconds(edge, weights, elapsed_seconds, from_node)
            .effective
    }

    /// Raw and effective seconds for leaving `from_node` along an edge at `elapsed_seconds`.
    #[inline]
    pub fn edge_seconds(
        &self,
        edge: usize,
        weights: &Weights,
        elapsed_seconds: f64,
        from_node: usize,
    ) -> EdgeSeconds {
        let kind = self.graph.kind(edge);
        match kind {
            EdgeKind::Board | EdgeKind::Ride | EdgeKind::Access => {
                if !self.transit_forward(edge, from_node)
                    || (kind == EdgeKind::Board && !weights.allow_transit)
                {
                    EdgeSeconds {
                        raw: 0.0,
                        effective: f64::INFINITY,
                    }
                } else if kind == EdgeKind::Access {
                    let raw = self.graph.duration_seconds(edge);
                    EdgeSeconds {
                        raw,
                        effective: raw,
                    }
                } else {
                    let raw = if kind == EdgeKind::Board {
                        self.board_seconds(edge, elapsed_seconds)
                    } else {
                        self.graph.duration_seconds(edge)
                    };
                    EdgeSeconds {
                        raw,
                        effective: raw * transit_multiplier(weights),
                    }
                }
            }
            EdgeKind::Ferry => {
                if !weights.allow_ferries {
                    EdgeSeconds {
                        raw: 0.0,
                        effective: f64::INFINITY,
                    }
                } else {
                    let (wait, crossing) = self.ferry_seconds(edge, from_node, elapsed_seconds);
                    // The weights discount the crossing, not the wait, else a later sailing wins.
                    EdgeSeconds {
                        raw: wait + crossing,
                        effective: wait + crossing * ferry_crossing_discount(weights),
                    }
                }
            }
            _ => {
                let walked = self
                    .graph
                    .walk_seconds(edge, edge_forward(self.graph, edge, from_node));
                let wait = self.crossing_wait(edge, from_node);
                // Added after the multiplier, since a shade preference discounting it would defeat it.
                let price = if weights.allow_crossings {
                    0.0
                } else {
                    wait * CROSSING_AVOID_MULTIPLE
                };
                EdgeSeconds {
                    raw: walked + wait,
                    effective: walked * self.edge_multiplier(edge, weights, elapsed_seconds)
                        + price,
                }
            }
        }
    }

    /// The A* lower bound on a meter's seconds along the straight line.
    pub fn walk_seconds_coeff(&self, weights: &Weights) -> f64 {
        self.min_multiplier(weights) / (WALK_METERS_PER_SECOND * self.graph.max_speed_factor())
    }

    /// Summed over every transit edge at zero wait, so it bounds any path's saving.
    pub fn transit_credit(&self, weights: &Weights) -> f64 {
        if !weights.allow_transit
            || self.fields.transit.is_none()
            || self.graph.board_edges().is_empty()
        {
            return 0.0;
        }
        let coeff = self.walk_seconds_coeff(weights);
        let multiplier = transit_multiplier(weights);
        let mut credit = 0.0;
        for &edge in self.graph.transit_edges() {
            let edge = edge as usize;
            // A board edge's wait has no lower bound, so its span inside a complex counts as saving.
            let cheapest = match self.graph.kind(edge) {
                EdgeKind::Ride => self.graph.duration_seconds(edge) * multiplier,
                EdgeKind::Access => self.graph.duration_seconds(edge),
                _ => 0.0,
            };
            credit += (coeff * self.graph.length(edge) - cheapest).max(0.0);
        }
        credit
    }

    fn quickest_ferry(&self, edge: usize) -> f64 {
        match &self.fields.ferries {
            Some(ferries) if ferries.covers(edge) => ferries.min_ride_seconds(edge),
            _ => self.graph.duration_seconds(edge),
        }
    }

    /// Summed over every ferry edge, since three hops of one line can save more than the best two.
    pub fn ferry_credit(&self, weights: &Weights) -> f64 {
        if !weights.allow_ferries {
            return 0.0;
        }
        let coeff = self.walk_seconds_coeff(weights);
        let discount = ferry_crossing_discount(weights);
        let mut credit = 0.0;
        for &edge in self.graph.ferry_edges() {
            let edge = edge as usize;
            credit +=
                (coeff * self.graph.length(edge) - self.quickest_ferry(edge) * discount).max(0.0);
        }
        credit
    }

    /// The least seconds per meter any edge allows; the caller takes the max with the credited estimate.
    pub fn heuristic_floor(&self, weights: &Weights) -> f64 {
        let mut floor = self.walk_seconds_coeff(weights);
        if weights.allow_ferries {
            let discount = ferry_crossing_discount(weights);
            for &edge in self.graph.ferry_edges() {
                let edge = edge as usize;
                let length = self.graph.length(edge);
                if length > 0.0 {
                    floor = floor.min((self.quickest_ferry(edge) * discount) / length);
                }
            }
        }
        if weights.allow_transit && self.fields.transit.is_some() {
            let multiplier = transit_multiplier(weights);
            floor = floor
                .min(self.graph.min_ride_sec_per_meter() * multiplier)
                .min(self.graph.min_access_sec_per_meter());
            for &edge in self.graph.board_edges() {
                let length = self.graph.length(edge as usize);
                if length > 0.0 {
                    floor = floor.min((BOARDING_SECONDS * multiplier) / length);
                }
            }
        }
        floor
    }
}

/// Floored so a ride is never free; shade and scenic factors don't apply underground.
pub fn transit_multiplier(weights: &Weights) -> f64 {
    (1.0 + weights.transit) * FERRY_FLOOR.max(1.0 - weights.shelter)
}

/// Floored like [`transit_multiplier`] so a crossing is never free.
pub fn ferry_crossing_discount(weights: &Weights) -> f64 {
    FERRY_FLOOR.max(1.0 - weights.ferry) * FERRY_FLOOR.max(1.0 - weights.shelter)
}
