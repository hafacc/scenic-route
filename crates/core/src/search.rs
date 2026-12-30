//! The A* route search and the route it reconstructs; a port of `findRoute` and its helpers in
//! web/src/routing/search.ts.
//!
//! The ferry and transit credits make the heuristic inconsistent, so nodes may reopen (no closed set).

use crate::cost::{Network, Weights, hill_fraction_of, hill_price_of};
use crate::graph::{EdgeKind, Graph, Side, TransitRoute};
use crate::snap::{Snap, haversine_meters};
use crate::walk::walk_seconds_per_meter;

/// A binary min-heap on f64 keys with lazy deletion, ordered exactly as the TS's `NodeHeap`.
pub(crate) struct NodeHeap {
    // (key, node) pairs side by side, since a sift reads both.
    entries: Vec<(f64, u32)>,
}

impl NodeHeap {
    pub fn new() -> Self {
        Self {
            entries: Vec::with_capacity(1024),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn push(&mut self, key: f64, id: usize) {
        let entries = &mut self.entries;
        let mut child = entries.len();
        entries.push((key, id as u32));
        while child > 0 {
            let parent = (child - 1) >> 1;
            if entries[parent].0 <= entries[child].0 {
                break;
            }
            entries.swap(parent, child);
            child = parent;
        }
    }

    pub fn peek_key(&self) -> f64 {
        self.entries[0].0
    }

    pub fn pop(&mut self) -> usize {
        let entries = &mut self.entries;
        let id = entries.swap_remove(0).1 as usize;
        let size = entries.len();
        let mut parent = 0;
        loop {
            let left = 2 * parent + 1;
            let right = left + 1;
            let mut smallest = parent;
            if left < size && entries[left].0 < entries[smallest].0 {
                smallest = left;
            }
            if right < size && entries[right].0 < entries[smallest].0 {
                smallest = right;
            }
            if smallest == parent {
                break;
            }
            entries.swap(parent, smallest);
            parent = smallest;
        }
        id
    }
}

/// Per-node search state, reset by the nodes it touched so reuse is cheaper than reallocating.
pub(crate) struct SearchLabels {
    distance: Vec<f64>,
    elapsed: Vec<f64>,
    parent_edge: Vec<i64>,
    heuristic: Vec<f64>,
    touched: Vec<u32>,
}

impl SearchLabels {
    pub fn new(node_count: usize) -> Self {
        Self {
            distance: vec![f64::INFINITY; node_count],
            elapsed: vec![0.0; node_count],
            parent_edge: vec![-1; node_count],
            heuristic: vec![-1.0; node_count],
            touched: Vec::new(),
        }
    }

    pub fn node_count(&self) -> usize {
        self.distance.len()
    }

    fn reset(&mut self) {
        for &node in &self.touched {
            let node = node as usize;
            self.distance[node] = f64::INFINITY;
            self.elapsed[node] = 0.0;
            self.parent_edge[node] = -1;
            self.heuristic[node] = -1.0;
        }
        self.touched.clear();
    }
}

/// Network meters to the destination from every node within a radius, infinite elsewhere.
pub fn network_meters_to(graph: &Graph, dest: &Snap, radius_meters: f64) -> Vec<f32> {
    let mut meters = vec![f32::INFINITY; graph.node_count()];
    let mut settled = vec![false; graph.node_count()];
    let dest_a = graph.node_a(dest.edge);
    let dest_b = graph.node_b(dest.edge);
    let mut heap = NodeHeap::new();
    meters[dest_a] = dest.meters_from_a as f32;
    meters[dest_b] = (graph.length(dest.edge) - dest.meters_from_a) as f32;
    heap.push(f64::from(meters[dest_a]), dest_a);
    heap.push(f64::from(meters[dest_b]), dest_b);
    while !heap.is_empty() {
        let key = heap.peek_key();
        let node = heap.pop();
        if key > f64::from(meters[node]) || key > radius_meters {
            continue;
        }
        settled[node] = true;
        for edge in graph.neighbors(node) {
            let neighbor = graph.other_end(edge, node);
            let reached = key + graph.length(edge);
            if reached < f64::from(meters[neighbor]) {
                meters[neighbor] = reached as f32;
                // Push the stored float, not the double, or the key sits above its label and reads as stale.
                heap.push(f64::from(meters[neighbor]), neighbor);
            }
        }
    }
    // A node the cap stopped short of holds an upper bound, so it falls back to the straight line.
    for (node, meters) in meters.iter_mut().enumerate() {
        if !settled[node] {
            *meters = f32::INFINITY;
        }
    }
    meters
}

/// One edge of a route.
#[derive(Clone, Debug, PartialEq)]
pub struct RouteStep {
    /// The edge.
    pub edge: usize,
    /// Whether it was traveled a to b.
    pub forward: bool,
    /// What the edge is.
    pub kind: EdgeKind,
    /// The stored side of a sidewalk, not flipped by travel; None for crossings, links and paths.
    pub side: Option<Side>,
    /// The edge's raw street name.
    pub name: Option<String>,
    /// The edge's tree cover, 0..1.
    pub cover: f64,
    /// Walked length; partial on the end edges.
    pub length_meters: f64,
}

/// Each attribute's seconds over a route; `shade` is the sunlit part, rides and boats count as sheltered.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RouteFactors {
    /// Under tree cover.
    pub tree: f64,
    /// In the sun (exposure, not shade).
    pub shade: f64,
    /// Passing landmarks.
    pub landmark: f64,
    /// Passing public art.
    pub art: f64,
    /// Beside roads and rail.
    pub highway: f64,
    /// On grades, as a share of the reference grade.
    pub hill: f64,
    /// Along nice commercial frontage.
    pub commercial: f64,
    /// Along industrial frontage.
    pub industrial: f64,
    /// In historic districts.
    pub historic: f64,
    /// Over open water on a bridge deck.
    pub bridge: f64,
    /// Under something overhead in the rain.
    pub shelter: f64,
    /// On the boat itself, the pier wait excluded.
    pub ferry: f64,
    /// The walk's pollen charge, as the cost prices it.
    pub pollen: f64,
}

impl RouteFactors {
    /// The value for a factor key; None for a factor the card carries no mean for.
    pub fn get(&self, factor: crate::cost::Factor) -> Option<f64> {
        use crate::cost::Factor;
        match factor {
            Factor::Tree => Some(self.tree),
            Factor::Shade => Some(self.shade),
            Factor::Landmark => Some(self.landmark),
            Factor::Art => Some(self.art),
            Factor::Highway => Some(self.highway),
            Factor::Hill => Some(self.hill),
            Factor::Commercial => Some(self.commercial),
            Factor::Industrial => Some(self.industrial),
            Factor::Historic => Some(self.historic),
            Factor::Bridge => Some(self.bridge),
            Factor::Shelter => Some(self.shelter),
            Factor::Ferry => Some(self.ferry),
            Factor::Pollen => Some(self.pollen),
            Factor::Familiar | Factor::Transit => None,
        }
    }

    fn map(&self, apply: impl Fn(f64) -> f64) -> Self {
        Self {
            tree: apply(self.tree),
            shade: apply(self.shade),
            landmark: apply(self.landmark),
            art: apply(self.art),
            highway: apply(self.highway),
            hill: apply(self.hill),
            commercial: apply(self.commercial),
            industrial: apply(self.industrial),
            historic: apply(self.historic),
            bridge: apply(self.bridge),
            shelter: apply(self.shelter),
            ferry: apply(self.ferry),
            pollen: apply(self.pollen),
        }
    }
}

/// Attribute-seconds as the cost multiplier prices them, where the chip reads otherwise or not at all.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PricedSeconds {
    /// Signed, sun positive.
    pub shade: f64,
    /// The squared grade share.
    pub hill: f64,
    /// The familiarity discount attribute.
    pub familiar: f64,
}

/// One train ridden.
#[derive(Clone, Debug, PartialEq)]
pub struct TransitLeg {
    /// The line.
    pub route: Option<TransitRoute>,
    /// The station boarded at.
    pub board_station: Option<String>,
    /// The station left at.
    pub alight_station: Option<String>,
    /// Stops ridden.
    pub stops: u32,
    /// The platform wait plus the boarding constant.
    pub wait_seconds: f64,
    /// Seconds aboard.
    pub ride_seconds: f64,
    /// The train caught, seconds from midnight of the departure day; None with no timetable.
    pub departure_seconds: Option<f64>,
}

/// One boat taken, which may cover several ferry steps of one line.
#[derive(Clone, Debug, PartialEq)]
pub struct FerryLeg {
    /// The route's name.
    pub route: Option<String>,
    /// Seconds on the pier.
    pub wait_seconds: f64,
    /// Seconds aboard; with no timetable, the baked figure, which fuses in an average wait.
    pub crossing_seconds: f64,
    /// Trains ridden before this boat, which puts it in trip order beside them.
    pub rides_before: usize,
    /// The ferry steps this boat covers.
    pub hops: usize,
    /// The sailing caught, seconds from midnight; None with no timetable.
    pub departure_seconds: Option<f64>,
}

/// A route the search found, with everything a route card and its directions read.
#[derive(Clone, Debug, PartialEq)]
pub struct RouteResult {
    /// The stitched path's latitudes, end edges trimmed at the snaps.
    pub lats: Vec<f64>,
    /// The stitched path's longitudes.
    pub lngs: Vec<f64>,
    /// The steps from start to destination.
    pub steps: Vec<RouteStep>,
    /// The priced seconds the search minimized; NaN on a result rebuilt from steps.
    pub cost: f64,
    /// Total distance, walking plus ferry and ride spans.
    pub length_meters: f64,
    /// Walking distance alone.
    pub walk_meters: f64,
    /// The ETA: undiscounted seconds over the steps, each at the clock time it is reached.
    pub travel_seconds: f64,
    /// The platform waits plus every ride.
    pub transit_seconds: f64,
    /// The trains ridden.
    pub rides: Vec<TransitLeg>,
    /// The boats taken.
    pub ferries: Vec<FerryLeg>,
    /// Each scenic attribute's share of the trip's time.
    pub factors: RouteFactors,
    /// The walked share, familiarity-weighted.
    pub familiar: f64,
    /// The walked share under scaffolding.
    pub sheds: f64,
    /// Undivided attribute-seconds, which a card's absolute scenic score sums.
    pub factor_seconds: RouteFactors,
    /// Attribute-seconds as the cost prices them.
    pub priced_seconds: PricedSeconds,
    /// Where the route starts.
    pub start: Snap,
    /// Where it ends.
    pub dest: Snap,
}

/// The node a step leaves from: where a crossing's wait is charged and a ferry boarded.
pub(crate) fn step_from(graph: &Graph, step: &RouteStep) -> usize {
    if step.forward {
        graph.node_a(step.edge)
    } else {
        graph.node_b(step.edge)
    }
}

/// A step's raw seconds at the clock time it is reached; end steps are partial walks.
pub(crate) fn step_seconds(network: &Network, step: &RouteStep, elapsed_seconds: f64) -> f64 {
    let from = step_from(network.graph, step);
    if step.kind == EdgeKind::Ferry || step.kind.is_transit() {
        network.raw_seconds(step.edge, from, elapsed_seconds)
    } else {
        step.length_meters * walk_seconds_per_meter(network.graph, step.edge, step.forward)
            + network.crossing_wait(step.edge, from)
    }
}

fn make_step(graph: &Graph, edge: usize, forward: bool, length_meters: f64) -> RouteStep {
    RouteStep {
        edge,
        forward,
        kind: graph.kind(edge),
        side: graph.side(edge),
        name: graph.name(edge).map(str::to_owned),
        cover: f64::from(graph.cover(edge)) / 255.0,
        length_meters,
    }
}

fn append_polyline(
    lngs_out: &mut Vec<f64>,
    lats_out: &mut Vec<f64>,
    (lngs, lats): (Vec<f64>, Vec<f64>),
    forward: bool,
    first: bool,
) {
    let count = lngs.len();
    for index in 0..count {
        let source = if forward { index } else { count - 1 - index };
        if !first && index == 0 {
            continue;
        }
        lngs_out.push(lngs[source]);
        lats_out.push(lats[source]);
    }
}

/// Consecutive hops of one line with no wait are one boat.
pub(crate) fn ferry_legs(
    network: &Network,
    steps: &[RouteStep],
    rides: &[TransitLeg],
) -> Vec<FerryLeg> {
    let graph = network.graph;
    if !steps.iter().any(|step| step.kind == EdgeKind::Ferry) {
        return Vec::new();
    }
    let mut legs: Vec<FerryLeg> = Vec::new();
    let mut open_boat = false;
    let mut boarded = 0;
    let mut elapsed_seconds = 0.0;
    for step in steps {
        if step.kind == EdgeKind::Ferry {
            let from = step_from(graph, step);
            let (wait, crossing) = network.ferry_seconds(step.edge, from, elapsed_seconds);
            let sailing = network
                .fields
                .ferries
                .as_ref()
                .and_then(|ferries| ferries.board(step.edge, from, elapsed_seconds));
            let route = sailing
                .and_then(|sailing| sailing.route)
                .or_else(|| graph.name(step.edge))
                .map(str::to_owned);
            match legs.last_mut() {
                Some(boat) if open_boat && wait == 0.0 && boat.route == route => {
                    boat.crossing_seconds += crossing;
                    boat.hops += 1;
                }
                _ => {
                    legs.push(FerryLeg {
                        route,
                        wait_seconds: wait,
                        crossing_seconds: crossing,
                        rides_before: boarded,
                        hops: 1,
                        departure_seconds: sailing.map(|sailing| sailing.departure),
                    });
                    open_boat = true;
                }
            }
            elapsed_seconds += wait + crossing;
            continue;
        }
        open_boat = false;
        if step.kind == EdgeKind::Board {
            elapsed_seconds += rides.get(boarded).map_or_else(
                || step_seconds(network, step, elapsed_seconds),
                |ride| ride.wait_seconds,
            );
            boarded += 1;
        } else {
            elapsed_seconds += step_seconds(network, step, elapsed_seconds);
        }
    }
    legs
}

/// Walked back from the destination and reversed: the interior edges and the start-edge node left by.
fn walk_parents(graph: &Graph, parent_edge: &[i64], best_dest_node: usize) -> (Vec<usize>, usize) {
    let mut interior = Vec::new();
    let mut node = best_dest_node;
    while parent_edge[node] != -1 {
        let edge = parent_edge[node] as usize;
        interior.push(edge);
        node = graph.other_end(edge, node);
    }
    interior.reverse();
    (interior, node)
}

/// The route's steps, path, timings, legs and factor shares from the search's parent tree.
fn reconstruct(
    network: &Network,
    start: &Snap,
    dest: &Snap,
    parent_edge: &[i64],
    best: &Best,
) -> RouteResult {
    if best.same_edge {
        same_edge_route(network, start, dest, best.total)
    } else {
        let (interior, seed) = walk_parents(network.graph, parent_edge, best.dest_node);
        stitch(
            network,
            start,
            dest,
            seed,
            &interior,
            best.dest_node,
            best.total,
        )
    }
}

/// A walk along the one edge both snaps lie on.
fn same_edge_route(network: &Network, start: &Snap, dest: &Snap, cost: f64) -> RouteResult {
    let graph = network.graph;
    let mut lngs = Vec::new();
    let mut lats = Vec::new();
    let forward = start.meters_from_a <= dest.meters_from_a;
    let low = start.meters_from_a.min(dest.meters_from_a);
    let high = start.meters_from_a.max(dest.meters_from_a);
    let steps = vec![make_step(graph, start.edge, forward, high - low)];
    let piece = graph.sub_edge_path(start.edge, low, high);
    append_polyline(&mut lngs, &mut lats, piece, forward, true);
    summarize(network, steps, lats, lngs, cost, start, dest)
}

/// The start edge's walked part from the snap to `seed`, the interior edges, then the dest edge's
/// part from `dest_node` to the snap.
fn stitch(
    network: &Network,
    start: &Snap,
    dest: &Snap,
    seed: usize,
    interior: &[usize],
    dest_node: usize,
    cost: f64,
) -> RouteResult {
    let graph = network.graph;
    let mut steps = Vec::new();
    let mut lngs = Vec::new();
    let mut lats = Vec::new();
    let start_length = graph.length(start.edge);
    let start_forward = seed == graph.node_b(start.edge);
    let (start_walked, start_piece) = if start_forward {
        (
            start_length - start.meters_from_a,
            graph.sub_edge_path(start.edge, start.meters_from_a, start_length),
        )
    } else {
        (
            start.meters_from_a,
            graph.sub_edge_path(start.edge, 0.0, start.meters_from_a),
        )
    };
    steps.push(make_step(graph, start.edge, start_forward, start_walked));
    append_polyline(&mut lngs, &mut lats, start_piece, start_forward, true);
    let mut previous = seed;
    for &edge in interior {
        let forward = graph.node_a(edge) == previous;
        steps.push(make_step(graph, edge, forward, graph.length(edge)));
        append_polyline(&mut lngs, &mut lats, graph.edge_path(edge), forward, false);
        previous = graph.other_end(edge, previous);
    }
    let dest_length = graph.length(dest.edge);
    let dest_forward = dest_node == graph.node_a(dest.edge);
    let (dest_walked, dest_piece) = if dest_forward {
        (
            dest.meters_from_a,
            graph.sub_edge_path(dest.edge, 0.0, dest.meters_from_a),
        )
    } else {
        (
            dest_length - dest.meters_from_a,
            graph.sub_edge_path(dest.edge, dest.meters_from_a, dest_length),
        )
    };
    steps.push(make_step(graph, dest.edge, dest_forward, dest_walked));
    append_polyline(&mut lngs, &mut lats, dest_piece, dest_forward, false);
    summarize(network, steps, lats, lngs, cost, start, dest)
}

/// A route rebuilt from its step codes (the edge, or -(edge + 1) walked b to a) exactly as a search
/// that found them would summarize it; None when the codes don't chain from `start` to `dest`.
pub(crate) fn rebuild_route(
    network: &Network,
    start: &Snap,
    dest: &Snap,
    codes: &[i64],
) -> Option<RouteResult> {
    let graph = network.graph;
    let decoded: Vec<(usize, bool)> = codes
        .iter()
        .map(|&code| {
            let (edge, forward) = if code >= 0 {
                (code, true)
            } else {
                (-(code + 1), false)
            };
            usize::try_from(edge)
                .ok()
                .filter(|&edge| edge < graph.edge_count())
                .map(|edge| (edge, forward))
        })
        .collect::<Option<_>>()?;
    let (&(first_edge, first_forward), &(last_edge, last_forward)) =
        (decoded.first()?, decoded.last()?);
    if first_edge != start.edge || last_edge != dest.edge {
        return None;
    }
    let result = if decoded.len() == 1 {
        same_edge_route(network, start, dest, f64::NAN)
    } else {
        let seed = if first_forward {
            graph.node_b(first_edge)
        } else {
            graph.node_a(first_edge)
        };
        let dest_node = if last_forward {
            graph.node_a(last_edge)
        } else {
            graph.node_b(last_edge)
        };
        let interior: Vec<usize> = decoded[1..decoded.len() - 1]
            .iter()
            .map(|&(edge, _)| edge)
            .collect();
        stitch(network, start, dest, seed, &interior, dest_node, f64::NAN)
    };
    let chained = result
        .steps
        .iter()
        .zip(&decoded)
        .all(|(step, &(edge, forward))| step.edge == edge && step.forward == forward);
    chained.then_some(result)
}

/// Timings, legs and factor sums over finished steps, each at the clock time it is reached.
fn summarize(
    network: &Network,
    steps: Vec<RouteStep>,
    lats: Vec<f64>,
    lngs: Vec<f64>,
    cost: f64,
    start: &Snap,
    dest: &Snap,
) -> RouteResult {
    let graph = network.graph;
    let mut length_meters = 0.0;
    let mut walk_meters = 0.0;
    let mut travel_seconds = 0.0;
    let mut transit_seconds = 0.0;
    let mut rides: Vec<TransitLeg> = Vec::new();
    let mut riding = false;
    let mut elapsed_seconds = 0.0;
    let shade_max_abs = network
        .fields
        .shade
        .as_ref()
        .map_or(0.0, crate::shade::ShadeField::max_abs);
    let mut familiar_seconds = 0.0;
    let mut shed_seconds = 0.0;
    let mut sums = RouteFactors::default();
    let mut priced = PricedSeconds::default();
    for step in &steps {
        length_meters += step.length_meters;
        if step.kind == EdgeKind::Ferry || step.kind.is_transit() {
            let seconds = step_seconds(network, step, elapsed_seconds);
            let from = step_from(graph, step);
            if step.kind == EdgeKind::Board {
                let departure = match (&network.fields.transit, graph.lane_of(step.edge)) {
                    (Some(transit), Some(lane)) => graph
                        .stop_index_of(step.edge)
                        .and_then(|stop| transit.board(lane, stop, elapsed_seconds)),
                    _ => None,
                };
                rides.push(TransitLeg {
                    route: graph.route_of(step.edge).cloned(),
                    board_station: graph.station_name(from).map(str::to_owned),
                    alight_station: None,
                    stops: 0,
                    wait_seconds: seconds,
                    ride_seconds: 0.0,
                    departure_seconds: departure.map(|departure| departure.departure),
                });
                riding = true;
            } else if step.kind == EdgeKind::Ride && riding && !graph.is_stay_aboard(step.edge) {
                if let Some(leg) = rides.last_mut() {
                    leg.stops += 1;
                    leg.ride_seconds += seconds;
                }
            } else if step.kind == EdgeKind::Access && riding {
                if let Some(leg) = rides.last_mut() {
                    leg.alight_station = graph
                        .station_name(graph.other_end(step.edge, from))
                        .map(str::to_owned);
                }
                riding = false;
            }
            travel_seconds += seconds;
            elapsed_seconds += seconds;
            if matches!(step.kind, EdgeKind::Board | EdgeKind::Ride) {
                transit_seconds += seconds;
                sums.shelter += seconds;
            } else if graph.is_station_transfer(step.edge) {
                sums.shelter += seconds;
            } else if step.kind == EdgeKind::Ferry {
                let (_, crossing) =
                    network.ferry_seconds(step.edge, from, elapsed_seconds - seconds);
                sums.shelter += crossing;
                sums.ferry += crossing;
            }
        } else {
            let edge = step.edge;
            walk_meters += step.length_meters;
            let seconds = step_seconds(network, step, elapsed_seconds);
            let share = |byte: u8| f64::from(byte) / 255.0;
            sums.tree += step.cover * seconds;
            sums.landmark += share(graph.landmark(edge)) * seconds;
            sums.art += share(graph.art(edge)) * seconds;
            sums.highway += share(graph.highway(edge)) * seconds;
            sums.hill += hill_fraction_of(graph, edge) * seconds;
            sums.commercial += share(graph.commercial(edge)) * seconds;
            sums.industrial += share(graph.industrial(edge)) * seconds;
            sums.historic += share(graph.historic(edge)) * seconds;
            sums.bridge += share(graph.bridge(edge)) * seconds;
            sums.pollen += network.pollen_attr(edge, elapsed_seconds) * seconds;
            familiar_seconds += network.familiar_share(edge) * seconds;
            let shed = network.shed(edge);
            shed_seconds += shed * seconds;
            sums.shelter += network.shelter_attr(edge, shed) * seconds;
            // Reads the deck's whole coverage, not its sun-slid share, as the TS does.
            let shade_attr = network.shade_attr(edge, elapsed_seconds, shed);
            sums.shade += 0_f64.max(shade_attr) * seconds;
            priced.shade += shade_attr * seconds;
            priced.hill += hill_price_of(graph, edge) * seconds;
            priced.familiar += network.familiar_attr(edge) * seconds;
            travel_seconds += seconds;
            elapsed_seconds += seconds;
        }
    }
    let factor_seconds = RouteFactors {
        shade: if shade_max_abs > 0.0 {
            sums.shade / shade_max_abs
        } else {
            0.0
        },
        ..sums
    };
    let share = |total: f64| {
        if travel_seconds > 0.0 {
            total / travel_seconds
        } else {
            0.0
        }
    };
    let ferries = ferry_legs(network, &steps, &rides);
    RouteResult {
        lats,
        lngs,
        cost,
        length_meters,
        walk_meters,
        travel_seconds,
        transit_seconds,
        ferries,
        rides,
        factors: factor_seconds.map(share),
        familiar: share(familiar_seconds),
        sheds: share(shed_seconds),
        factor_seconds,
        priced_seconds: priced,
        start: *start,
        dest: *dest,
        steps,
    }
}

/// Each step costed at the clock time it's reached, because a ferry's cost steps with the clock.
fn route_seconds(network: &Network, steps: &[RouteStep]) -> f64 {
    let mut elapsed = 0.0;
    for step in steps {
        elapsed += step_seconds(network, step, elapsed);
    }
    elapsed
}

/// The route walked the other way; the ETA is re-run, since a hill walked back climbs what it dropped.
pub(crate) fn reverse_result(network: &Network, result: &RouteResult) -> RouteResult {
    let steps: Vec<RouteStep> = result
        .steps
        .iter()
        .rev()
        .map(|step| RouteStep {
            forward: !step.forward,
            ..step.clone()
        })
        .collect();
    RouteResult {
        lats: result.lats.iter().rev().copied().collect(),
        lngs: result.lngs.iter().rev().copied().collect(),
        travel_seconds: route_seconds(network, &steps),
        // Only right because the one caller, a start drag, bars transit, so there are none to flip.
        rides: result.rides.clone(),
        ferries: ferry_legs(network, &steps, &result.rides),
        start: result.dest,
        dest: result.start,
        steps,
        ..result.clone()
    }
}

/// The least-cost route between two snaps, or None when nothing finite reaches the destination.
pub(crate) fn find_route(
    network: &Network,
    start: &Snap,
    dest: &Snap,
    weights: &Weights,
    labels: &mut SearchLabels,
    network_meters: Option<&[f32]>,
) -> Option<RouteResult> {
    let graph = network.graph;
    labels.reset();

    let walk_coeff = network.walk_seconds_coeff(weights);
    let credit = network.ferry_credit(weights) + network.transit_credit(weights);
    let floor = network.heuristic_floor(weights);
    let heuristic_of = |heuristic: &mut [f64], node: usize| -> f64 {
        if heuristic[node] < 0.0 {
            let along_network =
                network_meters.map_or(f64::INFINITY, |meters| f64::from(meters[node]));
            let meters = if along_network.is_finite() {
                along_network
            } else {
                haversine_meters(
                    graph.node_lat(node),
                    graph.node_lng(node),
                    dest.point.lat,
                    dest.point.lng,
                )
            };
            heuristic[node] = 0_f64.max(walk_coeff * meters - credit).max(floor * meters);
        }
        heuristic[node]
    };

    // The start edge's halves are walked in opposite directions, so a hill prices them differently.
    let start_a = graph.node_a(start.edge);
    let start_b = graph.node_b(start.edge);
    let start_multiplier = network.edge_multiplier(start.edge, weights, 0.0);
    let start_seconds_to_a = walk_seconds_per_meter(graph, start.edge, false);
    let start_seconds_to_b = walk_seconds_per_meter(graph, start.edge, true);
    let start_per_meter_to_a = start_multiplier * start_seconds_to_a;
    let start_per_meter_to_b = start_multiplier * start_seconds_to_b;
    let start_length = graph.length(start.edge);

    let dest_a = graph.node_a(dest.edge);
    let dest_b = graph.node_b(dest.edge);
    let dest_length = graph.length(dest.edge);
    // The dest edge is walked last, so its shade is the sun at arrival through whichever endpoint.
    let dest_per_meter_at = |elapsed: &[f64], node: usize| {
        network.edge_multiplier(dest.edge, weights, elapsed[node])
            * walk_seconds_per_meter(graph, dest.edge, node == dest_a)
    };

    let mut best = Best {
        total: f64::INFINITY,
        dest_node: usize::MAX,
        same_edge: false,
    };
    if start.edge == dest.edge {
        let forward = dest.meters_from_a > start.meters_from_a;
        best.consider(
            (dest.meters_from_a - start.meters_from_a).abs()
                * if forward {
                    start_per_meter_to_b
                } else {
                    start_per_meter_to_a
                },
            usize::MAX,
            true,
        );
    }

    let SearchLabels {
        distance,
        elapsed,
        parent_edge,
        heuristic,
        touched,
    } = labels;
    let mut heap = NodeHeap::new();
    distance[start_a] = start.meters_from_a * start_per_meter_to_a;
    distance[start_b] = (start_length - start.meters_from_a) * start_per_meter_to_b;
    elapsed[start_a] = start.meters_from_a * start_seconds_to_a;
    elapsed[start_b] = (start_length - start.meters_from_a) * start_seconds_to_b;
    touched.push(start_a as u32);
    touched.push(start_b as u32);
    let key_a = distance[start_a] + heuristic_of(heuristic, start_a);
    heap.push(key_a, start_a);
    let key_b = distance[start_b] + heuristic_of(heuristic, start_b);
    heap.push(key_b, start_b);

    while !heap.is_empty() {
        let key = heap.peek_key();
        if key >= best.total {
            break;
        }
        let node = heap.pop();
        // Lazy deletion: a stale entry has a key above the node's now-final f-value.
        if key > distance[node] + heuristic_of(heuristic, node) {
            continue;
        }
        if node == dest_a {
            best.consider(
                distance[dest_a] + dest.meters_from_a * dest_per_meter_at(elapsed, dest_a),
                dest_a,
                false,
            );
        }
        if node == dest_b {
            best.consider(
                distance[dest_b]
                    + (dest_length - dest.meters_from_a) * dest_per_meter_at(elapsed, dest_b),
                dest_b,
                false,
            );
        }
        for edge in graph.neighbors(node) {
            // A platform nobody may board is a dead end, so barring board edges cuts off the rest of transit.
            let kind = graph.kind(edge);
            if (!weights.allow_ferries && kind == EdgeKind::Ferry)
                || (!weights.allow_transit && kind == EdgeKind::Board)
            {
                continue;
            }
            let neighbor = graph.other_end(edge, node);
            let priced = network.edge_seconds(edge, weights, elapsed[node], node);
            let relaxed = distance[node] + priced.effective;
            // A cost-only label per node drops a costlier path that catches an earlier train: good, not optimal.
            if relaxed < distance[neighbor] {
                if distance[neighbor] == f64::INFINITY {
                    touched.push(neighbor as u32);
                }
                distance[neighbor] = relaxed;
                elapsed[neighbor] = elapsed[node] + priced.raw;
                parent_edge[neighbor] = edge as i64;
                let key = relaxed + heuristic_of(heuristic, neighbor);
                heap.push(key, neighbor);
            }
        }
    }

    if best.total == f64::INFINITY {
        return None;
    }
    Some(reconstruct(network, start, dest, parent_edge, &best))
}

/// The cheapest way onto the destination edge so far.
struct Best {
    total: f64,
    // The endpoint the route reaches the dest edge through; unused for a walk along the shared edge.
    dest_node: usize,
    same_edge: bool,
}

impl Best {
    fn consider(&mut self, total: f64, node: usize, same_edge: bool) {
        if total < self.total {
            self.total = total;
            self.dest_node = node;
            self.same_edge = same_edge;
        }
    }
}

/// A one-source search resumed across a drag's frames; never reopens a closed node, so it is exact
/// only with a consistent heuristic. A start drag runs it backward from the destination, with the
/// sun counted back from the arrival.
pub(crate) struct RouteSolver {
    source: Snap,
    weights: Weights,
    // Wall-clock seconds since departure at the source.
    sun_anchor_seconds: f64,
    // +1 counts the sun forward from the source, -1 backward.
    sun_direction: f64,
    distance: Vec<f64>,
    elapsed: Vec<f64>,
    parent_edge: Vec<i64>,
    closed: Vec<bool>,
    reached: Vec<usize>,
    source_per_meter_to_a: f64,
    source_per_meter_to_b: f64,
}

impl RouteSolver {
    pub fn new(
        network: &Network,
        source: &Snap,
        weights: &Weights,
        sun_anchor_seconds: f64,
        sun_direction: f64,
    ) -> Self {
        let graph = network.graph;
        let node_count = graph.node_count();
        let source_a = graph.node_a(source.edge);
        let source_b = graph.node_b(source.edge);
        // Priced at the source's wall-clock time: departure for a dest drag, arrival for a start drag.
        let multiplier =
            network.edge_multiplier(source.edge, weights, 0_f64.max(sun_anchor_seconds));
        let seconds_to_a = walk_seconds_per_meter(graph, source.edge, false);
        let seconds_to_b = walk_seconds_per_meter(graph, source.edge, true);
        let length = graph.length(source.edge);
        let mut distance = vec![f64::INFINITY; node_count];
        let mut elapsed = vec![0.0; node_count];
        distance[source_a] = source.meters_from_a * (multiplier * seconds_to_a);
        distance[source_b] = (length - source.meters_from_a) * (multiplier * seconds_to_b);
        elapsed[source_a] = source.meters_from_a * seconds_to_a;
        elapsed[source_b] = (length - source.meters_from_a) * seconds_to_b;
        Self {
            source: *source,
            weights: *weights,
            sun_anchor_seconds,
            sun_direction,
            distance,
            elapsed,
            parent_edge: vec![-1; node_count],
            closed: vec![false; node_count],
            reached: vec![source_a, source_b],
            source_per_meter_to_a: multiplier * seconds_to_a,
            source_per_meter_to_b: multiplier * seconds_to_b,
        }
    }

    // Floored at departure.
    fn sun_elapsed(&self, node: usize) -> f64 {
        let seconds = self.sun_anchor_seconds + self.sun_direction * self.elapsed[node];
        if seconds > 0.0 { seconds } else { 0.0 }
    }

    /// The route to `dest`, resuming the search until one of its ends settles.
    pub fn solve_approx(&mut self, network: &Network, dest: &Snap) -> Option<RouteResult> {
        let graph = network.graph;
        let weights = self.weights;
        let dest_a = graph.node_a(dest.edge);
        let dest_b = graph.node_b(dest.edge);
        let dest_length = graph.length(dest.edge);
        let dest_per_meter_at = |solver: &Self, node: usize| {
            network.edge_multiplier(dest.edge, &weights, solver.sun_elapsed(node))
                * walk_seconds_per_meter(graph, dest.edge, node == dest_a)
        };
        let mut best = Best {
            total: f64::INFINITY,
            dest_node: usize::MAX,
            same_edge: false,
        };
        if self.source.edge == dest.edge {
            let forward = dest.meters_from_a > self.source.meters_from_a;
            best.consider(
                (dest.meters_from_a - self.source.meters_from_a).abs()
                    * if forward {
                        self.source_per_meter_to_b
                    } else {
                        self.source_per_meter_to_a
                    },
                usize::MAX,
                true,
            );
        }
        // A merely reached endpoint's distance is tentative and a resumed search may improve it.
        if self.closed[dest_a] {
            best.consider(
                self.distance[dest_a] + dest.meters_from_a * dest_per_meter_at(self, dest_a),
                dest_a,
                false,
            );
        }
        if self.closed[dest_b] {
            best.consider(
                self.distance[dest_b]
                    + (dest_length - dest.meters_from_a) * dest_per_meter_at(self, dest_b),
                dest_b,
                false,
            );
        }
        if best.total < f64::INFINITY {
            return Some(reconstruct(
                network,
                &self.source,
                dest,
                &self.parent_edge,
                &best,
            ));
        }

        let walk_coeff = network.walk_seconds_coeff(&weights);
        let credit = network.ferry_credit(&weights) + network.transit_credit(&weights);
        let floor = network.heuristic_floor(&weights);
        let mut heuristic_cache = vec![-1.0; graph.node_count()];
        let mut heuristic_of = |node: usize| -> f64 {
            if heuristic_cache[node] < 0.0 {
                let meters = haversine_meters(
                    graph.node_lat(node),
                    graph.node_lng(node),
                    dest.point.lat,
                    dest.point.lng,
                );
                heuristic_cache[node] = 0_f64.max(walk_coeff * meters - credit).max(floor * meters);
            }
            heuristic_cache[node]
        };
        let mut heap = NodeHeap::new();
        for index in 0..self.reached.len() {
            let id = self.reached[index];
            if !self.closed[id] {
                let key = self.distance[id] + heuristic_of(id);
                heap.push(key, id);
            }
        }
        while !heap.is_empty() {
            let key = heap.peek_key();
            let node = heap.pop();
            if self.closed[node] {
                continue;
            }
            if key > self.distance[node] + heuristic_of(node) {
                continue;
            }
            self.closed[node] = true;
            if node == dest_a {
                best.consider(
                    self.distance[dest_a] + dest.meters_from_a * dest_per_meter_at(self, dest_a),
                    dest_a,
                    false,
                );
            }
            if node == dest_b {
                best.consider(
                    self.distance[dest_b]
                        + (dest_length - dest.meters_from_a) * dest_per_meter_at(self, dest_b),
                    dest_b,
                    false,
                );
            }
            // Expand before the goal test, so a later drag can still route through this dest endpoint.
            for edge in graph.neighbors(node) {
                let kind = graph.kind(edge);
                if (!weights.allow_ferries && kind == EdgeKind::Ferry)
                    || (!weights.allow_transit && kind == EdgeKind::Board)
                {
                    continue;
                }
                let neighbor = graph.other_end(edge, node);
                if self.closed[neighbor] {
                    continue;
                }
                let priced = network.edge_seconds(edge, &weights, self.sun_elapsed(node), node);
                let relaxed = self.distance[node] + priced.effective;
                if relaxed < self.distance[neighbor] {
                    if self.distance[neighbor] == f64::INFINITY {
                        self.reached.push(neighbor);
                    }
                    self.distance[neighbor] = relaxed;
                    self.elapsed[neighbor] = self.elapsed[node] + priced.raw;
                    self.parent_edge[neighbor] = edge as i64;
                    let key = relaxed + heuristic_of(neighbor);
                    heap.push(key, neighbor);
                }
            }
            // Approximate goal test: stop once a dest endpoint has settled.
            if best.total < f64::INFINITY {
                break;
            }
        }
        (best.total < f64::INFINITY)
            .then(|| reconstruct(network, &self.source, dest, &self.parent_edge, &best))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heap_pops_in_key_order() {
        let mut heap = NodeHeap::new();
        for (key, id) in [(3.0, 3), (1.0, 1), (2.0, 2), (0.5, 0)] {
            heap.push(key, id);
        }
        let mut popped = Vec::new();
        while !heap.is_empty() {
            popped.push(heap.pop());
        }
        assert_eq!(popped, vec![0, 1, 2, 3]);
    }
}
