//! Per-direction ferry sailings (FSCH v1); a port of web/src/routing/ferry-schedule.ts.

use std::collections::{HashMap, HashSet};

use crate::bytes::Reader;
use crate::calendar::LocalClock;
use crate::error::{DecodeError, check_version};
use crate::graph::Graph;
use crate::schedule::{
    DatedRecord, EXCEPTION_BYTES, SERVICE_BYTES, ScheduleFiles, ServiceCalendar, ServiceDay,
    ServiceException, decode_exceptions, decode_services, service_days,
};

const MAGIC: &str = "FSCH";
const FORMAT_VERSION: u32 = 1;
const HEADER_BYTES: usize = 40;
const LANE_BYTES: usize = 16;
const NO_ROUTE_NAME: u16 = 0xffff;

struct Lane {
    from_name: String,
    to_name: String,
    route: Option<String>,
    service: usize,
    // (seconds from midnight, crossing seconds)
    sailings: Vec<(f64, f64)>,
}

/// One dated FSCH record.
pub struct FerryRecord {
    first_day: u32,
    last_day: u32,
    services: Vec<ServiceCalendar>,
    exceptions: Vec<ServiceException>,
    lanes: Vec<Lane>,
}

impl DatedRecord for FerryRecord {
    fn first_day(&self) -> u32 {
        self.first_day
    }

    fn last_day(&self) -> u32 {
        self.last_day
    }

    fn decode_at(bytes: &[u8], offset: usize) -> Result<(Self, usize), DecodeError> {
        let reader = Reader::new(bytes, "ferry schedule");
        reader.magic(offset, MAGIC)?;
        check_version(
            "ferry schedule",
            u32::from(reader.u16(offset + 4)?),
            FORMAT_VERSION,
        )?;
        let first_day = reader.u32(offset + 8)?;
        let last_day = reader.u32(offset + 12)?;
        let service_count = reader.usize(offset + 16)?;
        let exception_count = reader.usize(offset + 20)?;
        let lane_count = reader.usize(offset + 24)?;
        let departure_bytes = reader.usize(offset + 28)?;
        let name_table_offset = offset + reader.usize(offset + 32)?;
        let record_bytes = reader.usize(offset + 36)?;

        let names = reader.string_table(name_table_offset)?;
        let name = |id: u16| names.get(usize::from(id)).cloned().unwrap_or_default();
        let service_offset = offset + HEADER_BYTES;
        let services = decode_services(&reader, service_offset, service_count)?;
        let exception_offset = service_offset + service_count * SERVICE_BYTES;
        let exceptions = decode_exceptions(&reader, exception_offset, exception_count)?;
        let lane_offset = exception_offset + exception_count * EXCEPTION_BYTES;
        let departure_offset = lane_offset + lane_count * LANE_BYTES;
        if departure_offset + departure_bytes > name_table_offset {
            return Err(DecodeError::Invalid(
                "ferry schedule departure blob overruns the name table".to_owned(),
            ));
        }

        let mut lanes = Vec::with_capacity(lane_count);
        for index in 0..lane_count {
            let record = lane_offset + index * LANE_BYTES;
            let route_id = reader.u16(record + 4)?;
            let count = reader.u16(record + 8)?;
            let mut cursor = departure_offset + reader.usize(record + 12)?;
            let mut at = 0_u64;
            let mut sailings = Vec::with_capacity(usize::from(count));
            for _ in 0..count {
                at += reader.unsigned_varint(&mut cursor)?;
                sailings.push((at as f64, reader.unsigned_varint(&mut cursor)? as f64));
            }
            lanes.push(Lane {
                from_name: name(reader.u16(record)?),
                to_name: name(reader.u16(record + 2)?),
                route: (route_id != NO_ROUTE_NAME)
                    .then(|| names.get(usize::from(route_id)).cloned())
                    .flatten(),
                service: usize::from(reader.u16(record + 6)?),
                sailings,
            });
        }

        let record = Self {
            first_day,
            last_day,
            services,
            exceptions,
            lanes,
        };
        Ok((record, offset + record_bytes))
    }
}

/// A city's ferry timetable files.
pub type FerrySchedule = ScheduleFiles<FerryRecord>;

impl FerrySchedule {
    /// Decodes `ferry-schedule/<city>.bin` and, if the caller has it, `<city>-past.bin`.
    pub fn from_bytes(current: &[u8], past: Option<&[u8]>) -> Result<Self, DecodeError> {
        Self::decode(current, past)
    }

    /// The day's sailings on this graph's ferry edges, or None for a day before any record.
    pub fn timetable(&self, graph: &Graph, clock: &LocalClock) -> Option<FerryTimetable> {
        self.record_for(clock.shifted_day(0))
            .map(|record| FerryTimetable::resolve(graph, record, clock))
    }
}

/// A boat caught.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sailing<'a> {
    /// Seconds from midnight of the routed day; a next-day boat reads past 86400.
    pub departure: f64,
    /// Seconds on the pier.
    pub wait: f64,
    /// Seconds aboard.
    pub crossing: f64,
    /// The route's name, if the feed gives one.
    pub route: Option<&'a str>,
}

pub(crate) struct Sailings {
    pub(crate) departures: Vec<f64>,
    pub(crate) crossings: Vec<f64>,
    pub(crate) routes: Vec<Option<String>>,
}

pub(crate) struct EdgeSailings {
    pub(crate) node_a: usize,
    pub(crate) node_b: usize,
    pub(crate) forward: Option<Sailings>,
    pub(crate) backward: Option<Sailings>,
}

/// One departure's boats, per ferry edge and direction.
pub struct FerryTimetable {
    pub(crate) departure_seconds_of_day: f64,
    pub(crate) covered: HashSet<usize>,
    pub(crate) sailings: HashMap<usize, EdgeSailings>,
    pub(crate) min_ride: HashMap<usize, f64>,
}

// Routes sharing a stop pair are separate lanes; merged, you board whichever boat leaves next.
fn sailings_for(
    record: &FerryRecord,
    days: &[ServiceDay],
    from_name: &str,
    to_name: &str,
) -> Option<Sailings> {
    let mut merged: Vec<(f64, f64, Option<String>)> = Vec::new();
    for day in days {
        for lane in &record.lanes {
            if lane.from_name != from_name
                || lane.to_name != to_name
                || !day.services.contains(&lane.service)
            {
                continue;
            }
            for &(at, crossing) in &lane.sailings {
                merged.push((at + day.offset, crossing, lane.route.clone()));
            }
        }
    }
    if merged.is_empty() {
        return None;
    }
    merged.sort_by(|left, right| left.0.total_cmp(&right.0));
    Some(Sailings {
        departures: merged.iter().map(|sailing| sailing.0).collect(),
        crossings: merged.iter().map(|sailing| sailing.1).collect(),
        routes: merged.into_iter().map(|sailing| sailing.2).collect(),
    })
}

impl FerryTimetable {
    fn resolve(graph: &Graph, record: &FerryRecord, clock: &LocalClock) -> Self {
        let days = service_days(&record.services, &record.exceptions, clock);
        let scheduled: HashSet<(&str, &str)> = record
            .lanes
            .iter()
            .map(|lane| (lane.from_name.as_str(), lane.to_name.as_str()))
            .collect();
        let mut covered = HashSet::new();
        let mut sailings = HashMap::new();
        let mut min_ride = HashMap::new();
        for &edge in graph.ferry_edges() {
            let edge = edge as usize;
            let Some((name_a, name_b)) = graph.ferry_endpoint_names(edge) else {
                continue;
            };
            if !scheduled.contains(&(name_a.as_str(), name_b.as_str()))
                && !scheduled.contains(&(name_b.as_str(), name_a.as_str()))
            {
                continue; // no lane by these names: this edge keeps the graph's baked figure
            }
            covered.insert(edge);
            let forward = sailings_for(record, &days, name_a, name_b);
            let backward = sailings_for(record, &days, name_b, name_a);
            if forward.is_none() && backward.is_none() {
                continue; // scheduled, but not on these days
            }
            let least = [&forward, &backward]
                .into_iter()
                .flatten()
                .flat_map(|side| side.crossings.iter().copied())
                .fold(f64::INFINITY, f64::min);
            min_ride.insert(edge, least);
            sailings.insert(
                edge,
                EdgeSailings {
                    node_a: graph.node_a(edge),
                    node_b: graph.node_b(edge),
                    forward,
                    backward,
                },
            );
        }
        Self {
            departure_seconds_of_day: f64::from(clock.seconds_of_day),
            covered,
            sailings,
            min_ride,
        }
    }

    /// Whether the record names this edge's piers at all; an unnamed edge keeps the baked figure.
    pub fn covers(&self, edge: usize) -> bool {
        self.covered.contains(&edge)
    }

    /// The next boat from `from_node` after `elapsed_seconds`, or None once the last has gone.
    pub fn board(
        &self,
        edge: usize,
        from_node: usize,
        elapsed_seconds: f64,
    ) -> Option<Sailing<'_>> {
        let lanes = self.sailings.get(&edge)?;
        let side = if from_node == lanes.node_a {
            lanes.forward.as_ref()
        } else if from_node == lanes.node_b {
            lanes.backward.as_ref()
        } else {
            None
        }?;
        let wall = self.departure_seconds_of_day + elapsed_seconds;
        let next = side
            .departures
            .partition_point(|&departure| departure < wall);
        let departure = *side.departures.get(next)?;
        Some(Sailing {
            departure,
            wait: departure - wall,
            crossing: side.crossings[next],
            route: side.routes[next].as_deref(),
        })
    }

    /// The quickest crossing with no wait, the A* ferry credit's lower bound.
    pub fn min_ride_seconds(&self, edge: usize) -> f64 {
        self.min_ride.get(&edge).copied().unwrap_or(f64::INFINITY)
    }
}
