//! Sidewalk sheds (the shed file, v1) and the per-edge deck coverage the cost model reads; a port of
//! web/src/routing/shed-file.ts and the coverage half of sheds.ts.

use std::collections::HashMap;

use crate::calendar::{LocalClock, days_from_civil, parse_iso_day};
use crate::error::DecodeError;
use crate::graph::{Graph, durable_key};
use crate::phenology::rain_tau;
use crate::shade::{SCHEDULE_BUCKETS, SCHEDULE_STEP_SECONDS, schedule_bucket};
use crate::sun::sun_position;

const FORMAT_VERSION: &str = "1";
const FRACTION_SCALE: f64 = 255.0;
const COVERAGE_CEILING: f64 = 254.0;
const DEPTH_SCALE: f64 = 10.0;
const DEGREES: f64 = std::f64::consts::PI / 180.0;
/// Unmeasured; DOB requires 8 ft of clearance and typical decks run 12-15 ft.
pub const DECK_HEIGHT_METERS: f64 = 4.0;
/// The measured feed's median is 3.7 m.
pub const DEFAULT_DECK_DEPTH_METERS: f64 = 4.0;
/// The narrowest buildable deck; less is mismeasured.
pub const MIN_DECK_DEPTH_METERS: f64 = 2.4;
// At 0.5 degrees the translate is already 458 m; clamping keeps a sun along the street at 0, not NaN.
const MIN_ELEVATION_DEG: f64 = 0.5;
/// A real shed's fascia, posts and netting still cut oblique light; bites only at a low sun.
pub const SHED_OBLIQUE_FLOOR: f64 = 0.15;

fn deck_depth(depth: f64) -> f64 {
    MIN_DECK_DEPTH_METERS.max(if depth > 0.0 {
        depth
    } else {
        DEFAULT_DECK_DEPTH_METERS
    })
}

// Length-weighted mean on doubled angles, since a street has no forward end.
fn edge_bearing(graph: &Graph, edge: usize) -> f64 {
    let (lngs, lats) = graph.edge_path(edge);
    let mut sum_sin = 0.0;
    let mut sum_cos = 0.0;
    for segment in 0..lngs.len().saturating_sub(1) {
        let east = (lngs[segment + 1] - lngs[segment]) * libm::cos(lats[segment] * DEGREES);
        let north = lats[segment + 1] - lats[segment];
        let length = libm::hypot(east, north);
        let bearing = libm::atan2(east, north);
        sum_sin += length * libm::sin(2.0 * bearing);
        sum_cos += length * libm::cos(2.0 * bearing);
    }
    libm::atan2(sum_sin, sum_cos) / 2.0
}
/// The feed drops permits for a few days around a renewal, so a gap this short is one shed.
pub const MERGE_TOLERANCE_DAYS: i64 = 14;

/// Day 0 of the shed file's day numbers, 2026-03-02.
fn epoch_day() -> i64 {
    days_from_civil(2026, 3, 2)
}

/// One placed stretch of a shed, keyed by durable key; t0 and t1 are fractions of the edge.
#[derive(Clone, Copy, Debug)]
struct Span {
    key: u64,
    t0: f64,
    t1: f64,
    // Meters across the pavement; 0 (or NaN, from an older file) where unmeasured.
    depth: f64,
}

/// A permit's runs and placement.
struct Job {
    // First and last day number of each run, ascending; an open run ends on `seen`.
    runs: Vec<i64>,
    spans: Vec<Span>,
}

/// A city's whole shed file, placed against one graph's key space.
pub struct ShedHistory {
    key_space: String,
    seen: i64,
    jobs: Vec<Job>,
}

fn day_of(iso: &str) -> Result<i64, DecodeError> {
    parse_iso_day(iso)
        .map(|day| day - epoch_day())
        .ok_or_else(|| DecodeError::Invalid(format!("{iso:?} is not a day")))
}

fn number<T: std::str::FromStr>(text: &str) -> Result<T, DecodeError> {
    text.parse()
        .map_err(|_| DecodeError::Invalid(format!("{text:?} is not a number")))
}

impl ShedHistory {
    /// Parses `sheds/<city>/sheds.tsv`; columns are found by name, so an added one doesn't break this.
    pub fn parse(text: &str) -> Result<Self, DecodeError> {
        let lines: Vec<&str> = text.split('\n').collect();
        let mut header: HashMap<&str, &str> = HashMap::new();
        let mut at = 0;
        while at < lines.len() && !lines[at].split('\t').any(|field| field == "job") {
            let mut fields = lines[at].split('\t');
            let name = fields.next().unwrap_or_default();
            header.insert(name, fields.next().unwrap_or_default());
            at += 1;
        }
        let version = header.get("version").copied();
        if version != Some(FORMAT_VERSION) {
            return Err(DecodeError::Invalid(format!(
                "not a v{FORMAT_VERSION} shed file (version {})",
                version.unwrap_or("none")
            )));
        }
        let names: Vec<&str> = lines
            .get(at)
            .copied()
            .unwrap_or_default()
            .split('\t')
            .collect();
        let column = |name: &str| {
            names
                .iter()
                .position(|&column| column == name)
                .ok_or_else(|| DecodeError::Invalid(format!("the shed file has no {name} column")))
        };
        let runs_column = column("runs")?;
        let spans_column = column("spans")?;
        let seen = day_of(header.get("seen").copied().unwrap_or_default())?;

        let mut jobs = Vec::new();
        for line in lines.iter().skip(at + 1).filter(|line| !line.is_empty()) {
            let fields: Vec<&str> = line.split('\t').collect();
            let field = |index: usize| fields.get(index).copied().unwrap_or_default();
            let mut runs = Vec::new();
            for run in field(runs_column).split(',') {
                let mut days = run.split("..");
                runs.push(day_of(days.next().unwrap_or_default())?);
                runs.push(match days.next() {
                    Some("") => seen,
                    Some(last) => day_of(last)?,
                    None => return Err(DecodeError::Invalid(format!("{run:?} is not a run"))),
                });
            }
            let spans_text = field(spans_column);
            let mut spans = Vec::new();
            if !spans_text.is_empty() {
                for span in spans_text.split(' ') {
                    let parts: Vec<&str> = span.split(':').collect();
                    if parts.len() < 5 {
                        return Err(DecodeError::Invalid(format!("{span:?} is not a span")));
                    }
                    spans.push(Span {
                        key: durable_key(number(parts[0])?, number(parts[1])?, number(parts[2])?),
                        t0: number::<f64>(parts[3])? / FRACTION_SCALE,
                        t1: number::<f64>(parts[4])? / FRACTION_SCALE,
                        depth: match parts.get(5) {
                            Some(depth) => number::<f64>(depth)? / DEPTH_SCALE,
                            None => f64::NAN,
                        },
                    });
                }
            }
            jobs.push(Job { runs, spans });
        }
        Ok(Self {
            key_space: header
                .get("keySpace")
                .copied()
                .unwrap_or_default()
                .to_owned(),
            seen,
            jobs,
        })
    }

    /// The key space hash the spans were placed against.
    pub fn key_space(&self) -> &str {
        &self.key_space
    }
}

// Whether the job's merged stretch of runs holds `day`; the last stays open while a renewal could extend it.
fn standing_on(job: &Job, seen: i64, day: i64) -> bool {
    let runs = &job.runs;
    if runs.len() < 2 {
        return false;
    }
    let mut first = runs[0];
    let mut last = runs[1];
    let mut run = 2;
    while run <= runs.len() {
        if run < runs.len() && runs[run] - last <= MERGE_TOLERANCE_DAYS {
            last = runs[run + 1];
            run += 2;
            continue;
        }
        let close = if run == runs.len() && seen - last < MERGE_TOLERANCE_DAYS {
            None
        } else {
            Some(last)
        };
        if first <= day && close.is_none_or(|close| day <= close) {
            return true;
        }
        if run < runs.len() {
            first = runs[run];
            last = runs[run + 1];
        }
        run += 2;
    }
    false
}

/// The shed day number of the departure's local date.
pub(crate) fn shed_day(clock: &LocalClock) -> i64 {
    clock.epoch_day() - epoch_day()
}

/// Per edge, the share of it under a deck that stands on the day and the deck's mean measured depth.
pub(crate) fn shed_coverage(
    graph: &Graph,
    history: &ShedHistory,
    day: i64,
) -> Vec<(usize, f64, f64)> {
    let standing: Vec<&Job> = history
        .jobs
        .iter()
        .filter(|job| standing_on(job, history.seen, day))
        .collect();
    let mut wanted: HashMap<u64, Option<usize>> = HashMap::new();
    for job in &standing {
        for span in &job.spans {
            wanted.insert(span.key, None);
        }
    }
    for edge in 0..graph.edge_count() {
        if let Some(key) = graph.durable_key(edge)
            && let Some(slot) = wanted.get_mut(&key)
        {
            *slot = Some(edge);
        }
    }
    // In first-seen order, so each edge's sum adds its spans in the TS's order.
    let mut order: Vec<usize> = Vec::new();
    // (covered, depth-weighted sum, measured weight)
    let mut decks: HashMap<usize, (f64, f64, f64)> = HashMap::new();
    for job in &standing {
        for span in &job.spans {
            let Some(Some(edge)) = wanted.get(&span.key).copied() else {
                continue; // this graph has no edge by that durable name
            };
            let deck = decks.entry(edge).or_insert_with(|| {
                order.push(edge);
                (0.0, 0.0, 0.0)
            });
            let along = span.t1 - span.t0;
            deck.0 += along;
            if span.depth > 0.0 {
                deck.1 += along * span.depth;
                deck.2 += along;
            }
        }
    }
    order
        .into_iter()
        .map(|edge| {
            let (covered, depth, weight) = decks[&edge];
            let depth = if weight > 0.0 { depth / weight } else { 0.0 };
            (edge, covered.min(1.0), depth)
        })
        .collect()
}

/// One stretch of a shed standing on a day, on an edge of the graph its history was placed on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StandingSpan {
    /// The edge.
    pub edge: usize,
    /// Where the stretch starts, as a fraction of the edge.
    pub t0: f64,
    /// Where it ends.
    pub t1: f64,
}

/// The shed day number of a local date: days since the shed file's first day, 2026-03-02.
pub fn shed_day_of(clock: &LocalClock) -> i64 {
    shed_day(clock)
}

/// Each shed standing on `day`, as its spans this graph has an edge for, in the file's order;
/// none when the history was placed against another graph.
pub fn standing_sheds(graph: &Graph, history: &ShedHistory, day: i64) -> Vec<Vec<StandingSpan>> {
    if graph.identity().key_hash != history.key_space {
        return Vec::new();
    }
    let standing: Vec<&Job> = history
        .jobs
        .iter()
        .filter(|job| standing_on(job, history.seen, day))
        .collect();
    let mut wanted: HashMap<u64, Option<usize>> = HashMap::new();
    for job in &standing {
        for span in &job.spans {
            wanted.insert(span.key, None);
        }
    }
    for edge in 0..graph.edge_count() {
        if let Some(key) = graph.durable_key(edge)
            && let Some(slot) = wanted.get_mut(&key)
        {
            *slot = Some(edge);
        }
    }
    standing
        .iter()
        .map(|job| {
            job.spans
                .iter()
                .filter_map(|span| {
                    let edge = wanted.get(&span.key).copied().flatten()?;
                    Some(StandingSpan {
                        edge,
                        t0: span.t0,
                        t1: span.t1,
                    })
                })
                .collect()
        })
        .collect()
}

/// The per-edge deck coverage and the day's rain interception, for the shelter and avoid-shed terms.
pub struct ShedField {
    pub(crate) coverage: Vec<u8>,
    // Per decked edge: how deep its deck runs across the pavement, and the way the edge runs.
    pub(crate) depth: HashMap<usize, (f64, f64)>,
    // Per schedule bucket: meters the sun slides a deck's shadow, and the sun's azimuth in radians.
    pub(crate) translate: Vec<f64>,
    pub(crate) sun_azimuth: Vec<f64>,
    pub(crate) rain_tau: f64,
    pub(crate) max_coverage: f64,
}

impl ShedField {
    /// The field from a shed file for the departure's day; a file placed on another graph is an error.
    ///
    /// The sun is aimed separately, by [`ShedField::aim`].
    pub fn build(
        graph: &Graph,
        history: Option<&ShedHistory>,
        clock: &LocalClock,
        evergreen: bool,
    ) -> Result<Self, DecodeError> {
        let mut coverage = vec![0_u8; graph.edge_count()];
        let mut depths = HashMap::new();
        let mut max_byte = 0;
        if let Some(history) = history {
            if graph.identity().key_hash != history.key_space {
                return Err(DecodeError::Invalid(format!(
                    "the shed artifact was placed against key space {}, this graph's is {}",
                    history.key_space,
                    graph.identity().key_hash
                )));
            }
            for (edge, covered, depth) in shed_coverage(graph, history, shed_day(clock)) {
                let byte = (covered * 255.0).round().min(COVERAGE_CEILING) as u8;
                coverage[edge] = byte;
                depths.insert(
                    edge,
                    (
                        f64::from(deck_depth(depth) as f32),
                        f64::from(edge_bearing(graph, edge) as f32),
                    ),
                );
                max_byte = max_byte.max(byte);
            }
        }
        Ok(Self {
            coverage,
            depth: depths,
            translate: vec![0.0; SCHEDULE_BUCKETS],
            sun_azimuth: vec![0.0; SCHEDULE_BUCKETS],
            rain_tau: rain_tau(clock, evergreen),
            max_coverage: f64::from(max_byte) / 255.0,
        })
    }

    /// The canopy-only field: no decks, only the day's rain interception.
    pub fn without_decks(graph: &Graph, clock: &LocalClock, evergreen: bool) -> Self {
        Self {
            coverage: vec![0; graph.edge_count()],
            depth: HashMap::new(),
            translate: vec![0.0; SCHEDULE_BUCKETS],
            sun_azimuth: vec![0.0; SCHEDULE_BUCKETS],
            rain_tau: rain_tau(clock, evergreen),
            max_coverage: 0.0,
        }
    }

    /// Points the sun along the schedule from a departure instant, seen from the city's center.
    pub fn aim(&mut self, departure_ms: f64, center: (f64, f64)) {
        for bucket in 0..SCHEDULE_BUCKETS {
            let when = departure_ms + bucket as f64 * SCHEDULE_STEP_SECONDS * 1000.0;
            let (elevation, azimuth) = sun_position(when, center.0, center.1);
            self.translate[bucket] =
                DECK_HEIGHT_METERS / libm::tan(elevation.max(MIN_ELEVATION_DEG) * DEGREES);
            self.sun_azimuth[bucket] = azimuth * DEGREES;
        }
    }

    /// The share of an edge a deck shades at that point of the walk: lit once the sun's
    /// across-street slide passes the deck's depth.
    #[inline]
    pub fn shade(&self, edge: usize, elapsed_seconds: f64) -> f64 {
        let covered = self.coverage(edge);
        if covered == 0.0 {
            return 0.0;
        }
        let (depth, bearing) = self.depth.get(&edge).copied().unwrap_or((0.0, 0.0));
        let bucket = schedule_bucket(elapsed_seconds);
        let across = self.translate[bucket] * libm::sin(self.sun_azimuth[bucket] - bearing).abs();
        covered * SHED_OBLIQUE_FLOOR.max(1.0 - across / depth)
    }

    /// The share of an edge under a deck, 0..1.
    #[inline]
    pub fn coverage(&self, edge: usize) -> f64 {
        f64::from(self.coverage[edge]) / 255.0
    }

    /// The share of rain a crown overhead keeps off on the day.
    pub fn rain_tau(&self) -> f64 {
        self.rain_tau
    }

    /// The greatest coverage over every edge.
    pub fn max_coverage(&self) -> f64 {
        self.max_coverage
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(runs: &[i64]) -> Job {
        Job {
            runs: runs.to_vec(),
            spans: Vec::new(),
        }
    }

    #[test]
    fn merges_short_gaps_and_keeps_the_last_run_open() {
        let seen = 100;
        // Two runs 10 days apart are one shed.
        assert!(standing_on(&job(&[0, 20, 30, 50]), seen, 25));
        // A run ending near `seen` is still standing.
        assert!(standing_on(&job(&[0, 95]), seen, 400));
        // One ended long ago is not.
        assert!(!standing_on(&job(&[0, 50]), seen, 60));
    }

    #[test]
    fn parses_the_header_and_columns_by_name() {
        let text = "version\t1\nkeySpace\tabc\nseen\t2026-03-12\njob\truns\tspans\nj1\t2026-03-02..\t5:1:0:0:255:30\n";
        let history = ShedHistory::parse(text).ok();
        let history = history.as_ref();
        assert_eq!(history.map(|history| history.seen), Some(10));
        assert_eq!(
            history.map(|history| history.jobs[0].runs.clone()),
            Some(vec![0, 10])
        );
        assert_eq!(
            history.map(|history| history.jobs[0].spans[0].t1),
            Some(1.0)
        );
    }
}
