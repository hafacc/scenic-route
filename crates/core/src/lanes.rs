//! Lines that share a corridor drawn side by side in lanes, as the ferries and the subway are.
//!
//! A port of `laneRibbons` in `web/src/tiles/polylines.ts` (which lane each line takes where), of
//! `web/src/map/lanes.ts` (each line smoothed, densified and cut where its lane changes), and of
//! the ferries' smoothing, `roundedPath` (`web/src/tiles/ferry-curve.ts`). The order of every sum and set follows the TypeScript, so the
//! lanes and vertices come out as the web's.

use std::collections::HashMap;

use crate::mvt::{project_x, project_y};
use crate::overlay_json::{
    FeatureCollection, METERS_PER_DEGREE_LAT, Property, js_hypot, meters_per_lng, unproject,
};
use crate::polylines::Polyline;

// Mercator scales uniformly with zoom, so a direction taken at any zoom holds at all of them.
const NORMAL_ZOOM: u32 = 0;
// Max stretch of a mitred normal before the corner is cut, so a doubled-back vertex can't fling it.
const MITER_LIMIT: f64 = 2.0;
// Cap on a parting's vote in cells; uncapped, steep departures outvote gentle ones.
const VOTE_CAP_CELLS: f64 = 1.0;
// Below this angle the two lines are crossing rather than sharing, which says nothing about
// orientation.
const MAX_PARALLEL_DEGREES: f64 = 30.0;
// Lanes this close are one lane: blends are long, so a real step is never this small.
const SAME_LANE: f64 = 1e-9;
// How many original segments ahead a densified point may be matched to its lane.
const MATCH_WINDOW: usize = 8;

const NEIGHBORS: [(i64, i64); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (1, -1),
    (-1, 1),
    (-1, -1),
];

/// A polyline and the route whose lane order it stacks in.
pub(crate) struct RoutedPolyline<'a> {
    pub polyline: &'a Polyline,
    pub route: usize,
}

/// How lines are grouped into lanes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LaneOptions {
    /// Routes closer than this share a lane stack.
    pub cell_meters: f64,
    /// Distance over which a route slides between lanes.
    pub blend_meters: f64,
    /// Where the distances above are measured.
    pub latitude: f64,
}

/// One line's lane at each vertex and the normals its lanes are offset along.
pub(crate) struct Ribbon {
    pub lanes: Vec<f64>,
    pub normal_x: Vec<f64>,
    pub normal_y: Vec<f64>,
}

// `Math.sign`, which keeps a zero's sign.
fn js_sign(value: f64) -> f64 {
    if value == 0.0 || value.is_nan() {
        value
    } else {
        value.signum()
    }
}

struct Walked {
    sample_lngs: Vec<f64>,
    sample_lats: Vec<f64>,
    sample_dir_x: Vec<f64>,
    sample_dir_y: Vec<f64>,
}

// Resampled at half a cell because shapes are coarse in open water, leaving cells between vertices.
fn walk(Polyline { lngs, lats }: &Polyline, cell_lng: f64, cell_lat: f64) -> Walked {
    let count = lngs.len();
    let mut walked = Walked {
        sample_lngs: Vec::new(),
        sample_lats: Vec::new(),
        sample_dir_x: Vec::new(),
        sample_dir_y: Vec::new(),
    };
    let mut last_dir_x = 0.0;
    let mut last_dir_y = 0.0;
    for vertex in 0..count.saturating_sub(1) {
        let delta_lng = lngs[vertex + 1] - lngs[vertex];
        let delta_lat = lats[vertex + 1] - lats[vertex];
        let delta_x =
            project_x(lngs[vertex + 1], NORMAL_ZOOM) - project_x(lngs[vertex], NORMAL_ZOOM);
        let delta_y =
            project_y(lats[vertex + 1], NORMAL_ZOOM) - project_y(lats[vertex], NORMAL_ZOOM);
        let projected = js_hypot(delta_x, delta_y);
        if projected > 0.0 {
            last_dir_x = delta_x / projected;
            last_dir_y = delta_y / projected;
        }
        let steps = (js_hypot(delta_lng / cell_lng, delta_lat / cell_lat) * 2.0)
            .ceil()
            .max(1.0) as usize;
        for step in 0..steps {
            let along = step as f64 / steps as f64;
            walked.sample_lngs.push(lngs[vertex] + delta_lng * along);
            walked.sample_lats.push(lats[vertex] + delta_lat * along);
            walked.sample_dir_x.push(last_dir_x);
            walked.sample_dir_y.push(last_dir_y);
        }
    }
    walked
        .sample_lngs
        .push(lngs.last().copied().unwrap_or(f64::NAN));
    walked
        .sample_lats
        .push(lats.last().copied().unwrap_or(f64::NAN));
    walked.sample_dir_x.push(last_dir_x);
    walked.sample_dir_y.push(last_dir_y);
    walked
}

const NO_CELL: usize = usize::MAX;

// Every occupied cell, resolved once because every pass below reads it.
struct Occupancy {
    id_of: HashMap<(i64, i64), usize>,
    // Per cell, the routes running there in the order they arrived, as a JavaScript Set keeps them.
    routes: Vec<Vec<usize>>,
    adjoining: Vec<usize>,
    sampled: Vec<Vec<usize>>,
}

fn cell_key(lng: f64, lat: f64, cell_lng: f64, cell_lat: f64) -> (i64, i64) {
    (
        (lng / cell_lng).floor() as i64,
        (lat / cell_lat).floor() as i64,
    )
}

fn occupancy_of(
    lines: &[RoutedPolyline<'_>],
    walked: &[Walked],
    cell_lng: f64,
    cell_lat: f64,
) -> Occupancy {
    let mut id_of = HashMap::new();
    let mut cells: Vec<(i64, i64)> = Vec::new();
    let mut routes: Vec<Vec<usize>> = Vec::new();
    let sampled = walked
        .iter()
        .zip(lines)
        .map(|(samples, line)| {
            samples
                .sample_lngs
                .iter()
                .zip(&samples.sample_lats)
                .map(|(&lng, &lat)| {
                    let key = cell_key(lng, lat, cell_lng, cell_lat);
                    let cell = *id_of.entry(key).or_insert_with(|| {
                        cells.push(key);
                        routes.push(Vec::new());
                        cells.len() - 1
                    });
                    if !routes[cell].contains(&line.route) {
                        routes[cell].push(line.route);
                    }
                    cell
                })
                .collect()
        })
        .collect();
    let mut adjoining = vec![NO_CELL; cells.len() * NEIGHBORS.len()];
    for (cell, (cell_x, cell_y)) in cells.iter().enumerate() {
        for (side, (along_x, along_y)) in NEIGHBORS.iter().enumerate() {
            if let Some(&neighbor) = id_of.get(&(cell_x + along_x, cell_y + along_y)) {
                adjoining[cell * NEIGHBORS.len() + side] = neighbor;
            }
        }
    }
    Occupancy {
        id_of,
        routes,
        adjoining,
        sampled,
    }
}

// Per cell, 1 where the route runs, tapering to 0 over `blend_meters` walked through occupied cells.
fn presence_of(
    Occupancy {
        routes, adjoining, ..
    }: &Occupancy,
    route: usize,
    cell_meters: f64,
    blend_meters: f64,
) -> Vec<f64> {
    let mut spread = vec![f64::INFINITY; routes.len()];
    let mut pending = Vec::new();
    for (cell, running) in routes.iter().enumerate() {
        if running.contains(&route) {
            spread[cell] = 0.0;
            pending.push(cell);
        }
    }
    let steps: Vec<f64> = NEIGHBORS
        .iter()
        .map(|&(along_x, along_y)| {
            cell_meters
                * if along_x != 0 && along_y != 0 {
                    std::f64::consts::SQRT_2
                } else {
                    1.0
                }
        })
        .collect();
    let mut head = 0;
    while head < pending.len() {
        let cell = pending[head];
        for (side, step) in steps.iter().enumerate() {
            let neighbor = adjoining[cell * steps.len() + side];
            let reach = spread[cell] + step;
            if neighbor != NO_CELL && reach < spread[neighbor] && reach < blend_meters {
                spread[neighbor] = reach;
                pending.push(neighbor);
            }
        }
        head += 1;
    }
    spread
        .into_iter()
        .map(|reach| {
            if reach == f64::INFINITY {
                0.0
            } else {
                1.0 - reach / blend_meters
            }
        })
        .collect()
}

// Meters per projected unit; mercator is conformal, so one factor covers both axes.
fn meters_per_pixel(latitude: f64) -> f64 {
    (meters_per_lng(latitude) * 360.0) / (256.0 * 2_f64.powi(NORMAL_ZOOM as i32))
}

struct Grid {
    cell_lng: f64,
    cell_lat: f64,
    cell_meters: f64,
    blend_meters: f64,
}

// Per route pair, meters, positive where the higher-numbered wants the higher lane. Each parting
// votes for the side the leaver swung off to, so it needn't cross the bundle.
fn parting_votes(
    lines: &[RoutedPolyline<'_>],
    walked: &[Walked],
    Occupancy {
        routes, sampled, ..
    }: &Occupancy,
    senses: &[f64],
    grid: &Grid,
    meters_per_unit: f64,
) -> HashMap<(usize, usize), f64> {
    let mut votes: HashMap<(usize, usize), f64> = HashMap::new();
    let mut cast = |route: usize, other: usize, lateral: f64| {
        let capped = js_sign(lateral) * lateral.abs().min(VOTE_CAP_CELLS * grid.cell_meters);
        let key = (route.min(other), route.max(other));
        let vote = votes.entry(key).or_insert(0.0);
        *vote += if route < other { -capped } else { capped };
    };

    let projected: Vec<(Vec<f64>, Vec<f64>)> = walked
        .iter()
        .map(|samples| {
            (
                samples
                    .sample_lngs
                    .iter()
                    .map(|&lng| project_x(lng, NORMAL_ZOOM))
                    .collect(),
                samples
                    .sample_lats
                    .iter()
                    .map(|&lat| project_y(lat, NORMAL_ZOOM))
                    .collect(),
            )
        })
        .collect();

    let reach = |index: usize, sample: usize, step: isize| -> usize {
        let Walked {
            sample_lngs,
            sample_lats,
            ..
        } = &walked[index];
        let mut at = sample;
        let mut traveled = 0.0;
        while traveled < grid.blend_meters {
            let next = at as isize + step;
            if next < 0 || next as usize >= sample_lngs.len() {
                break;
            }
            let next = next as usize;
            traveled += js_hypot(
                (sample_lngs[next] - sample_lngs[at]) / grid.cell_lng,
                (sample_lats[next] - sample_lats[at]) / grid.cell_lat,
            ) * grid.cell_meters;
            at = next;
        }
        at
    };

    // The corridor is the chord behind, not the local direction: a route already turning would
    // measure 0.
    let lateral_of = |index: usize, sample: usize, step: isize| -> f64 {
        let Walked {
            sample_dir_x,
            sample_dir_y,
            ..
        } = &walked[index];
        let (pixel_x, pixel_y) = &projected[index];
        let away = reach(index, sample, step);
        let back = reach(index, sample, -step);
        let along_x = (pixel_x[sample] - pixel_x[back]) * step as f64;
        let along_y = (pixel_y[sample] - pixel_y[back]) * step as f64;
        let length = js_hypot(along_x, along_y);
        let dir_x = if length > 0.0 {
            along_x / length
        } else {
            sample_dir_x[sample]
        };
        let dir_y = if length > 0.0 {
            along_y / length
        } else {
            sample_dir_y[sample]
        };
        senses[index]
            * ((pixel_x[away] - pixel_x[sample]) * dir_y
                - (pixel_y[away] - pixel_y[sample]) * dir_x)
            * meters_per_unit
    };

    for (index, line) in lines.iter().enumerate() {
        let cells = &sampled[index];
        // Company can only change at a cell crossing; each lateral is read at most once per crossing.
        for sample in 0..cells.len().saturating_sub(1) {
            if cells[sample] != cells[sample + 1] {
                let here = &routes[cells[sample]];
                let next = &routes[cells[sample + 1]];
                let mut leaving = None;
                let mut joining = None;
                for &other in here {
                    if other != line.route && !next.contains(&other) {
                        let lateral = *leaving.get_or_insert_with(|| lateral_of(index, sample, 1));
                        cast(line.route, other, lateral);
                    }
                }
                for &other in next {
                    if other != line.route && !here.contains(&other) {
                        let lateral =
                            *joining.get_or_insert_with(|| lateral_of(index, sample + 1, -1));
                        cast(line.route, other, lateral);
                    }
                }
            }
        }
    }
    votes
}

// Rank per route minimizing unsatisfied votes: linear ordering, NP-hard but tiny, so greedy.
// The ranks come back in rank order.
fn lane_order(routes: &[usize], votes: &HashMap<(usize, usize), f64>) -> Vec<(usize, usize)> {
    let count = routes.len();
    let mut wants = vec![0.0; count * count];
    for first in 0..count {
        for second in 0..count {
            let left = routes[first];
            let right = routes[second];
            let vote = votes
                .get(&(left.min(right), left.max(right)))
                .copied()
                .unwrap_or(0.0);
            wants[first * count + second] = if left < right { vote } else { -vote };
        }
    }
    let pull: Vec<f64> = (0..count)
        .map(|route| {
            let mut total = 0.0;
            for other in 0..count {
                total += wants[route * count + other];
            }
            total
        })
        .collect();
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by(|&left, &right| {
        let difference = pull[right] - pull[left];
        if difference < 0.0 {
            std::cmp::Ordering::Less
        } else if difference > 0.0 {
            std::cmp::Ordering::Greater
        } else {
            left.cmp(&right)
        }
    });

    // A move flips order only with the routes it passes, so its gain is their sum.
    for _ in 0..count {
        let mut improved = false;
        for from in 0..order.len() {
            for to in 0..order.len() {
                let mut gain = 0.0;
                let low = (from + 1).min(to);
                let high = (from as isize - 1).max(to as isize);
                let mut at = low as isize;
                while at <= high {
                    let index = at as usize;
                    if index != from {
                        gain += if index > from { -2.0 } else { 2.0 }
                            * wants[order[from] * count + order[index]];
                    }
                    at += 1;
                }
                if gain > 0.0 {
                    let moved = order.remove(from);
                    order.insert(to, moved);
                    improved = true;
                }
            }
        }
        if !improved {
            break;
        }
    }
    order
        .into_iter()
        .enumerate()
        .map(|(rank, route)| (routes[route], rank))
        .collect()
}

// Lane widths per vertex: presence of earlier-ranked routes in its cell, so lanes can't swap.
fn lane_tracks(
    lines: &[RoutedPolyline<'_>],
    occupancy: &Occupancy,
    ranks: &[(usize, usize)],
    grid: &Grid,
) -> Vec<Vec<f64>> {
    let presence: Vec<(usize, Vec<f64>)> = ranks
        .iter()
        .map(|&(route, rank)| {
            (
                rank,
                presence_of(occupancy, route, grid.cell_meters, grid.blend_meters),
            )
        })
        .collect();
    lines
        .iter()
        .map(|line| {
            let own = ranks
                .iter()
                .find(|(route, _)| *route == line.route)
                .map_or(0, |&(_, rank)| rank);
            line.polyline
                .lngs
                .iter()
                .zip(&line.polyline.lats)
                .map(|(&lng, &lat)| {
                    match occupancy
                        .id_of
                        .get(&cell_key(lng, lat, grid.cell_lng, grid.cell_lat))
                    {
                        None => 0.0,
                        Some(&cell) => {
                            let mut lane = 0.0;
                            for (rank, present) in &presence {
                                if *rank < own {
                                    lane += present[cell];
                                }
                            }
                            lane
                        }
                    }
                })
                .collect()
        })
        .collect()
}

// From the whole polyline, not a tile's clipped piece, which would step the ribbon at every seam.
fn offset_normals(lngs: &[f64], lats: &[f64], sense: f64) -> (Vec<f64>, Vec<f64>) {
    let count = lngs.len();
    if count < 2 {
        return (vec![0.0; count], vec![0.0; count]);
    }
    let pixel_x: Vec<f64> = lngs
        .iter()
        .map(|&lng| project_x(lng, NORMAL_ZOOM))
        .collect();
    let pixel_y: Vec<f64> = lats
        .iter()
        .map(|&lat| project_y(lat, NORMAL_ZOOM))
        .collect();

    // Each span's own perpendicular; a side carried through a >90° turn disagrees with other lines.
    let mut span_x = vec![0.0; count - 1];
    let mut span_y = vec![0.0; count - 1];
    let mut last_x = 0.0;
    let mut last_y = 1.0;
    for span in 0..count - 1 {
        let delta_x = pixel_x[span + 1] - pixel_x[span];
        let delta_y = pixel_y[span + 1] - pixel_y[span];
        let length = js_hypot(delta_x, delta_y);
        if length > 0.0 {
            last_x = (sense * delta_y) / length;
            last_y = (-sense * delta_x) / length;
        }
        span_x[span] = last_x;
        span_y[span] = last_y;
    }

    let mut normal_x = vec![0.0; count];
    let mut normal_y = vec![0.0; count];
    for vertex in 0..count {
        let before = vertex.saturating_sub(1);
        let after = vertex.min(count - 2);
        let sum_x = span_x[before] + span_x[after];
        let sum_y = span_y[before] + span_y[after];
        let length = js_hypot(sum_x, sum_y);
        if length == 0.0 {
            normal_x[vertex] = span_x[after];
            normal_y[vertex] = span_y[after];
        } else {
            let cosine = (sum_x * span_x[after] + sum_y * span_y[after]) / length;
            let miter = 1.0 / cosine.max(1.0 / MITER_LIMIT);
            normal_x[vertex] = (sum_x / length) * miter;
            normal_y[vertex] = (sum_y / length) * miter;
        }
    }
    (normal_x, normal_y)
}

// A line's mean heading within one cell.
struct Heading {
    line: usize,
    x: f64,
    y: f64,
    samples: f64,
}

// Union-find carrying each line's sense relative to its root.
struct Senses {
    parent: Vec<usize>,
    flipped: Vec<u8>,
}

impl Senses {
    fn find(&mut self, node: usize) -> (usize, u8) {
        let mut root = node;
        let mut flip = 0;
        while self.parent[root] != root {
            flip ^= self.flipped[root];
            root = self.parent[root];
        }
        let mut step = node;
        let mut step_flip = flip;
        while self.parent[step] != step {
            let next = self.parent[step];
            let next_flip = step_flip ^ self.flipped[step];
            self.parent[step] = root;
            self.flipped[step] = step_flip;
            step = next;
            step_flip = next_flip;
        }
        (root, flip)
    }
}

// Per line, +1 or -1, agreed per bundle: source lines run either way, so lanes would mirror.
fn orientations(
    lines: &[RoutedPolyline<'_>],
    walked: &[Walked],
    occupancy: &Occupancy,
) -> Vec<f64> {
    let mut headings: Vec<Vec<Heading>> = occupancy.routes.iter().map(|_| Vec::new()).collect();
    for (index, samples) in walked.iter().enumerate() {
        for sample in 0..samples.sample_dir_x.len() {
            let cell = &mut headings[occupancy.sampled[index][sample]];
            match cell.iter_mut().rev().find(|heading| heading.line == index) {
                Some(heading) => {
                    heading.x += samples.sample_dir_x[sample];
                    heading.y += samples.sample_dir_y[sample];
                    heading.samples += 1.0;
                }
                None => cell.push(Heading {
                    line: index,
                    x: samples.sample_dir_x[sample],
                    y: samples.sample_dir_y[sample],
                    samples: 1.0,
                }),
            }
        }
    }

    let min_parallel_cosine = ((MAX_PARALLEL_DEGREES * std::f64::consts::PI) / 180.0).cos();
    // Mean headings, so a line turning within a cell votes with less than unit weight.
    let mut votes: HashMap<(usize, usize), f64> = HashMap::new();
    for cell in &headings {
        let present: Vec<(usize, f64, f64)> = cell
            .iter()
            .map(|heading| {
                (
                    heading.line,
                    heading.x / heading.samples,
                    heading.y / heading.samples,
                )
            })
            .collect();
        for first in 0..present.len() {
            for second in first + 1..present.len() {
                let (first_line, first_x, first_y) = present[first];
                let (second_line, second_x, second_y) = present[second];
                let vote = first_x * second_x + first_y * second_y;
                let cosine = vote / (js_hypot(first_x, first_y) * js_hypot(second_x, second_y));
                if cosine.abs() >= min_parallel_cosine {
                    *votes.entry((first_line, second_line)).or_insert(0.0) += vote;
                }
            }
        }
    }

    let mut senses_tree = Senses {
        parent: (0..lines.len()).collect(),
        flipped: vec![0; lines.len()],
    };
    let mut edges: Vec<(usize, usize, f64)> = votes
        .into_iter()
        .map(|((first, second), weight)| (first, second, weight))
        .collect();
    edges.sort_by(|left, right| {
        right
            .2
            .abs()
            .partial_cmp(&left.2.abs())
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(left.0.cmp(&right.0))
            .then(left.1.cmp(&right.1))
    });
    for &(first, second, weight) in &edges {
        let (from_root, from_flip) = senses_tree.find(first);
        let (to_root, to_flip) = senses_tree.find(second);
        if from_root != to_root {
            senses_tree.parent[from_root] = to_root;
            senses_tree.flipped[from_root] = from_flip ^ to_flip ^ u8::from(weight < 0.0);
        }
    }
    let mut senses: Vec<f64> = (0..lines.len())
        .map(|index| {
            if senses_tree.find(index).1 != 0 {
                -1.0
            } else {
                1.0
            }
        })
        .collect();

    // The tree drops a cycle's last vote, not its weakest, so let single flips repair it.
    let mut neighbors: Vec<Vec<(usize, f64)>> = vec![Vec::new(); lines.len()];
    for &(first, second, weight) in &edges {
        neighbors[first].push((second, weight));
        neighbors[second].push((first, weight));
    }
    for _ in 0..lines.len() {
        let mut improved = false;
        for line in 0..lines.len() {
            let mut satisfied = 0.0;
            for &(other, weight) in &neighbors[line] {
                satisfied += senses[line] * senses[other] * weight;
            }
            if satisfied < 0.0 {
                senses[line] = -senses[line];
                improved = true;
            }
        }
        if !improved {
            break;
        }
    }

    // Each bundle faces east off its combined chord.
    let mut chords: HashMap<usize, (f64, f64)> = HashMap::new();
    for (index, line) in lines.iter().enumerate() {
        let Polyline { lngs, lats } = line.polyline;
        let (root, _) = senses_tree.find(index);
        if lngs.len() > 1 {
            let last = lngs.len() - 1;
            let along_x = project_x(lngs[last], NORMAL_ZOOM) - project_x(lngs[0], NORMAL_ZOOM);
            let along_y = project_y(lats[last], NORMAL_ZOOM) - project_y(lats[0], NORMAL_ZOOM);
            let chord = chords.entry(root).or_insert((0.0, 0.0));
            chord.0 += senses[index] * along_x;
            chord.1 += senses[index] * along_y;
        }
    }
    for (index, sense) in senses.iter_mut().enumerate() {
        let (root, _) = senses_tree.find(index);
        let (along_x, along_y) = chords.get(&root).copied().unwrap_or((0.0, 0.0));
        let eastward = along_x > 0.0 || (along_x == 0.0 && along_y > 0.0);
        if !eastward {
            *sense = -*sense;
        }
    }
    senses
}

/// Each line's lanes and normals: lines of different routes sharing cells stack side by side.
pub(crate) fn lane_ribbons(lines: &[RoutedPolyline<'_>], options: LaneOptions) -> Vec<Ribbon> {
    let grid = Grid {
        cell_lat: options.cell_meters / METERS_PER_DEGREE_LAT,
        cell_lng: options.cell_meters / meters_per_lng(options.latitude),
        cell_meters: options.cell_meters,
        blend_meters: options.blend_meters,
    };
    let walked: Vec<Walked> = lines
        .iter()
        .map(|line| walk(line.polyline, grid.cell_lng, grid.cell_lat))
        .collect();
    let occupancy = occupancy_of(lines, &walked, grid.cell_lng, grid.cell_lat);
    // Senses first: lane order is read along the axis they fix.
    let senses = orientations(lines, &walked, &occupancy);
    let mut route_ids: Vec<usize> = lines.iter().map(|line| line.route).collect();
    route_ids.sort_unstable();
    route_ids.dedup();
    let votes = parting_votes(
        lines,
        &walked,
        &occupancy,
        &senses,
        &grid,
        meters_per_pixel(options.latitude),
    );
    let ranks = lane_order(&route_ids, &votes);
    let lanes = lane_tracks(lines, &occupancy, &ranks, &grid);
    lines
        .iter()
        .zip(lanes)
        .zip(senses)
        .map(|((line, lanes), sense)| {
            let (normal_x, normal_y) =
                offset_normals(&line.polyline.lngs, &line.polyline.lats, sense);
            Ribbon {
                lanes,
                normal_x,
                normal_y,
            }
        })
        .collect()
}

/// Where a smoothing draws its path: points, lines and cubic Béziers in projected pixels.
pub(crate) trait PathSink {
    fn move_to(&mut self, x: f64, y: f64);
    fn line_to(&mut self, x: f64, y: f64);
    fn bezier_curve_to(&mut self, control: [f64; 4], x: f64, y: f64);
}

/// A smoothing: draws a path through projected points.
pub(crate) type PathShape = fn(&mut dyn PathSink, &[f64], &[f64]);

/// The vertices more than `min_gap` from the last one kept.
pub(crate) fn kept_vertices(xs: &[f64], ys: &[f64], min_gap: f64) -> (Vec<f64>, Vec<f64>) {
    let mut kept_x: Vec<f64> = Vec::new();
    let mut kept_y: Vec<f64> = Vec::new();
    for (&x, &y) in xs.iter().zip(ys) {
        match (kept_x.last(), kept_y.last()) {
            (Some(&last_x), Some(&last_y)) if js_hypot(x - last_x, y - last_y) <= min_gap => {}
            _ => {
                kept_x.push(x);
                kept_y.push(y);
            }
        }
    }
    (kept_x, kept_y)
}

// GTFS repeats a terminal as stop and first shape point, a direction made of rounding error.
pub(crate) const MIN_GAP_PX: f64 = 0.25;

// Fillets, not the spline: a curve through every vertex bows a ferry's out-and-back legs apart.
const FILLET_RADIUS_PX: f64 = 14.0;
// A corner eats at most half of each segment, so two corners can never overlap and fold the line.
const MAX_SEGMENT_FRACTION: f64 = 0.5;
// A fillet cutting less than this off its vertex is invisible, so the corner stays a plain line.
const MIN_CUT_PX: f64 = 0.05;
// A quadratic's control point as a cubic's two; exact, not an approximation.
const QUADRATIC_AS_CUBIC: f64 = 2.0 / 3.0;

/// The ferries' smoothing: each corner rounded by a quadratic fillet.
pub(crate) fn rounded_path(sink: &mut dyn PathSink, xs: &[f64], ys: &[f64]) {
    let (kept_x, kept_y) = kept_vertices(xs, ys, MIN_GAP_PX);
    if kept_x.is_empty() {
        return;
    }
    sink.move_to(kept_x[0], kept_y[0]);
    for vertex in 1..kept_x.len().saturating_sub(1) {
        let in_x = kept_x[vertex] - kept_x[vertex - 1];
        let in_y = kept_y[vertex] - kept_y[vertex - 1];
        let out_x = kept_x[vertex + 1] - kept_x[vertex];
        let out_y = kept_y[vertex + 1] - kept_y[vertex];
        let in_length = js_hypot(in_x, in_y);
        let out_length = js_hypot(out_x, out_y);
        let trim = FILLET_RADIUS_PX
            .min(in_length * MAX_SEGMENT_FRACTION)
            .min(out_length * MAX_SEGMENT_FRACTION);
        let enter_x = kept_x[vertex] - (in_x / in_length) * trim;
        let enter_y = kept_y[vertex] - (in_y / in_length) * trim;
        let leave_x = kept_x[vertex] + (out_x / out_length) * trim;
        let leave_y = kept_y[vertex] + (out_y / out_length) * trim;
        // Depth cut off the corner: 0 on a straight, trim/2 on a reversal.
        let cut = js_hypot(
            enter_x + leave_x - 2.0 * kept_x[vertex],
            enter_y + leave_y - 2.0 * kept_y[vertex],
        ) / 4.0;
        if cut >= MIN_CUT_PX {
            sink.line_to(enter_x, enter_y);
            sink.bezier_curve_to(
                [
                    enter_x + (kept_x[vertex] - enter_x) * QUADRATIC_AS_CUBIC,
                    enter_y + (kept_y[vertex] - enter_y) * QUADRATIC_AS_CUBIC,
                    leave_x + (kept_x[vertex] - leave_x) * QUADRATIC_AS_CUBIC,
                    leave_y + (kept_y[vertex] - leave_y) * QUADRATIC_AS_CUBIC,
                ],
                leave_x,
                leave_y,
            );
        }
    }
    let last = kept_x.len() - 1;
    sink.line_to(kept_x[last], kept_y[last]);
}

// Collects a path's moves as points no further apart than `step`.
struct PointSink {
    xs: Vec<f64>,
    ys: Vec<f64>,
    step: f64,
}

impl PathSink for PointSink {
    fn move_to(&mut self, x: f64, y: f64) {
        self.xs.push(x);
        self.ys.push(y);
    }

    fn line_to(&mut self, x: f64, y: f64) {
        let from_x = self.xs.last().copied().unwrap_or(f64::NAN);
        let from_y = self.ys.last().copied().unwrap_or(f64::NAN);
        let pieces = (js_hypot(x - from_x, y - from_y) / self.step)
            .ceil()
            .max(1.0) as usize;
        for piece in 1..=pieces {
            self.xs
                .push(from_x + ((x - from_x) * piece as f64) / pieces as f64);
            self.ys
                .push(from_y + ((y - from_y) * piece as f64) / pieces as f64);
        }
    }

    fn bezier_curve_to(&mut self, control: [f64; 4], x: f64, y: f64) {
        let [control_x1, control_y1, control_x2, control_y2] = control;
        let from_x = self.xs.last().copied().unwrap_or(f64::NAN);
        let from_y = self.ys.last().copied().unwrap_or(f64::NAN);
        // The control polygon is never shorter than the curve.
        let reach = js_hypot(control_x1 - from_x, control_y1 - from_y)
            + js_hypot(control_x2 - control_x1, control_y2 - control_y1)
            + js_hypot(x - control_x2, y - control_y2);
        let pieces = (reach / self.step).ceil().max(1.0) as usize;
        for piece in 1..=pieces {
            let along = piece as f64 / pieces as f64;
            let rest = 1.0 - along;
            let from_weight = rest * rest * rest;
            let first_weight = 3.0 * rest * rest * along;
            let second_weight = 3.0 * rest * along * along;
            let to_weight = along * along * along;
            self.xs.push(
                from_weight * from_x
                    + first_weight * control_x1
                    + second_weight * control_x2
                    + to_weight * x,
            );
            self.ys.push(
                from_weight * from_y
                    + first_weight * control_y1
                    + second_weight * control_y2
                    + to_weight * y,
            );
        }
    }
}

/// A line with a lane number at every vertex.
pub(crate) struct LanePath {
    pub lngs: Vec<f64>,
    pub lats: Vec<f64>,
    pub lanes: Vec<f64>,
}

/// How a line is densified: its shape drawn at `zoom`, then cut so no piece exceeds `step_meters`.
#[derive(Clone, Copy)]
pub(crate) struct Densify {
    pub shape: PathShape,
    /// Tile zoom the shape's pixel constants are meant at.
    pub zoom: u32,
    /// Lanes are constant within a cell of this size, so averaging over it turns steps into ramps.
    pub cell_meters: f64,
    pub step_meters: f64,
    /// Where `step_meters` is measured.
    pub latitude: f64,
}

/// The line drawn through `shape` in ground units, as points at most `step_meters` apart, each
/// taking the lane averaged over one cell of line at the nearest place on the original line.
pub(crate) fn densify_lanes(
    lngs: &[f64],
    lats: &[f64],
    lanes: &[f64],
    options: Densify,
) -> LanePath {
    let zoom = options.zoom;
    let meters_per_px =
        (meters_per_lng(options.latitude) * 360.0) / (256.0 * 2_f64.powi(zoom as i32));
    let xs: Vec<f64> = lngs.iter().map(|&lng| project_x(lng, zoom)).collect();
    let ys: Vec<f64> = lats.iter().map(|&lat| project_y(lat, zoom)).collect();
    let mut line = PointSink {
        xs: Vec::new(),
        ys: Vec::new(),
        step: options.step_meters / meters_per_px,
    };
    (options.shape)(&mut line, &xs, &ys);

    // Distance along the line at each vertex, and the lane's running integral over it.
    let mut along = vec![0.0; xs.len()];
    let mut integral = vec![0.0; xs.len()];
    for vertex in 1..xs.len() {
        let length = js_hypot(xs[vertex] - xs[vertex - 1], ys[vertex] - ys[vertex - 1]);
        along[vertex] = along[vertex - 1] + length;
        integral[vertex] =
            integral[vertex - 1] + (length * (lanes[vertex - 1] + lanes[vertex])) / 2.0;
    }
    let total = along.last().copied().unwrap_or(0.0);
    let integral_to = |distance: f64| -> f64 {
        let mut vertex = 0;
        let mut high = along.len() - 1;
        while vertex < high {
            let middle = (vertex + high + 1) >> 1;
            if along[middle] <= distance {
                vertex = middle;
            } else {
                high = middle - 1;
            }
        }
        if vertex >= along.len() - 1 {
            integral[along.len() - 1]
        } else {
            let length = along[vertex + 1] - along[vertex];
            let into = distance - along[vertex];
            let share = if length > 0.0 { into / length } else { 0.0 };
            let lane_there = lanes[vertex] + (lanes[vertex + 1] - lanes[vertex]) * share;
            integral[vertex] + (into * (lanes[vertex] + lane_there)) / 2.0
        }
    };
    let half_window = options.cell_meters / meters_per_px / 2.0;
    let average_lane = |distance: f64| -> f64 {
        let from = (distance - half_window).max(0.0);
        let to = (distance + half_window).min(total);
        if to > from {
            (integral_to(to) - integral_to(from)) / (to - from)
        } else {
            lanes.first().copied().unwrap_or(0.0)
        }
    };

    let count = line.xs.len();
    let mut path = LanePath {
        lngs: Vec::with_capacity(count),
        lats: Vec::with_capacity(count),
        lanes: Vec::with_capacity(count),
    };
    let mut segment = 0;
    for point in 0..count {
        let point_x = line.xs[point];
        let point_y = line.ys[point];
        let mut best = f64::INFINITY;
        let mut best_segment = segment;
        let mut best_share = 0.0;
        let last = (segment + MATCH_WINDOW) as isize;
        let last = last.min(xs.len() as isize - 2);
        let mut candidate = segment as isize;
        while candidate <= last {
            let at = candidate as usize;
            let run_x = xs[at + 1] - xs[at];
            let run_y = ys[at + 1] - ys[at];
            let length = run_x * run_x + run_y * run_y;
            let share = if length > 0.0 {
                (((point_x - xs[at]) * run_x + (point_y - ys[at]) * run_y) / length).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let away = js_hypot(
                xs[at] + run_x * share - point_x,
                ys[at] + run_y * share - point_y,
            );
            if away < best {
                best = away;
                best_segment = at;
                best_share = share;
            }
            candidate += 1;
        }
        segment = best_segment;
        let distance = if along.len() > 1 {
            along[segment] + (along[segment + 1] - along[segment]) * best_share
        } else {
            0.0
        };
        let [lng, lat] = unproject(point_x, point_y, zoom);
        path.lngs.push(lng);
        path.lats.push(lat);
        path.lanes.push(average_lane(distance));
    }
    path
}

/// Which way a ribbon's normals point: +1 to the line's left on the map, -1 right, read where
/// they cross the line most squarely.
pub(crate) fn ribbon_sense(lngs: &[f64], lats: &[f64], normal_x: &[f64], normal_y: &[f64]) -> f64 {
    let mut strongest: f64 = 0.0;
    for vertex in 0..lngs.len().saturating_sub(1) {
        let run_x = project_x(lngs[vertex + 1], 0) - project_x(lngs[vertex], 0);
        let run_y = project_y(lats[vertex + 1], 0) - project_y(lats[vertex], 0);
        let length = js_hypot(run_x, run_y);
        if length > 0.0 {
            let cross = (normal_x[vertex] * run_y - normal_y[vertex] * run_x) / length;
            if cross.abs() > strongest.abs() {
                strongest = cross;
            }
        }
    }
    if strongest < 0.0 { -1.0 } else { 1.0 }
}

/// The property a lane feature carries: its signed offset in lanes, positive to the line's right.
const LANE_PROPERTY: &str = "lane";

/// Adds a lane path's line features: each stretch of one lane whole, each step of a blend on its
/// own carrying the mean of its ends, with `properties` then the lane (`-sense x lane`, as
/// MapLibre offsets to the right).
pub(crate) fn lane_features(
    collection: &mut FeatureCollection,
    LanePath { lngs, lats, lanes }: &LanePath,
    sense: f64,
    properties: &[(&str, Property<'_>)],
) {
    let mut piece = |from: usize, to: usize, lane: f64| {
        let mut tagged = properties.to_vec();
        tagged.push((LANE_PROPERTY, Property::Number(0.0 - sense * lane)));
        collection.line(
            (from..=to).map(|vertex| [lngs[vertex], lats[vertex]]),
            &tagged,
        );
    };
    let mut run_start = 0;
    for vertex in 0..lngs.len().saturating_sub(1) {
        if (lanes[vertex + 1] - lanes[vertex]).abs() > SAME_LANE {
            if vertex > run_start {
                piece(run_start, vertex, lanes[run_start]);
            }
            piece(
                vertex,
                vertex + 1,
                (lanes[vertex] + lanes[vertex + 1]) / 2.0,
            );
            run_start = vertex + 1;
        }
    }
    if lngs.len().saturating_sub(1) > run_start {
        piece(run_start, lngs.len() - 1, lanes[run_start]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(points: &[(f64, f64)]) -> Polyline {
        Polyline {
            lngs: points.iter().map(|point| point.0).collect(),
            lats: points.iter().map(|point| point.1).collect(),
        }
    }

    #[test]
    fn two_routes_on_one_track_take_two_lanes() {
        let first = line(&[(-74.0, 40.7), (-73.99, 40.7)]);
        let second = line(&[(-73.99, 40.7), (-74.0, 40.7)]);
        let ribbons = lane_ribbons(
            &[
                RoutedPolyline {
                    polyline: &first,
                    route: 0,
                },
                RoutedPolyline {
                    polyline: &second,
                    route: 1,
                },
            ],
            LaneOptions {
                cell_meters: 60.0,
                blend_meters: 400.0,
                latitude: 40.7,
            },
        );
        let lanes: Vec<f64> = ribbons.iter().map(|ribbon| ribbon.lanes[0]).collect();
        lanes
            .iter()
            .for_each(|lane| assert!(*lane == 0.0 || *lane == 1.0));
        assert_eq!(lanes[0] + lanes[1], 1.0);
        // The two run opposite ways, so their senses differ and their normals agree.
        assert_eq!(ribbons[0].normal_y[0], ribbons[1].normal_y[0]);
    }

    #[test]
    fn a_step_in_lane_cuts_the_line() {
        let mut collection = FeatureCollection::new();
        let path = LanePath {
            lngs: vec![0.0, 1.0, 2.0, 3.0],
            lats: vec![0.0; 4],
            lanes: vec![0.0, 0.0, 1.0, 1.0],
        };
        lane_features(&mut collection, &path, 1.0, &[]);
        let value: serde_json::Value = serde_json::from_slice(&collection.finish()).expect("JSON");
        let lanes: Vec<f64> = value["features"]
            .as_array()
            .expect("features")
            .iter()
            .map(|feature| feature["properties"]["lane"].as_f64().expect("a lane"))
            .collect();
        assert_eq!(lanes, [0.0, -0.5, -1.0]);
    }

    #[test]
    fn fillets_round_a_corner_and_keep_the_ends() {
        let mut sink = PointSink {
            xs: Vec::new(),
            ys: Vec::new(),
            step: 1.0,
        };
        rounded_path(&mut sink, &[0.0, 100.0, 100.0], &[0.0, 0.0, 100.0]);
        assert_eq!((sink.xs[0], sink.ys[0]), (0.0, 0.0));
        assert_eq!(sink.xs.last(), Some(&100.0));
        assert_eq!(sink.ys.last(), Some(&100.0));
        // The corner itself is cut.
        assert!(
            sink.xs
                .iter()
                .zip(&sink.ys)
                .all(|(&x, &y)| (x, y) != (100.0, 0.0))
        );
    }
}
