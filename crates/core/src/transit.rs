//! Train timetables as headway bands (TSCH v1); a port of web/src/routing/transit-schedule.ts.

use std::collections::{HashMap, HashSet};

use crate::bytes::Reader;
use crate::calendar::LocalClock;
use crate::error::{DecodeError, check_version};
use crate::schedule::{
    DatedRecord, EXCEPTION_BYTES, SERVICE_BYTES, ScheduleFiles, ServiceCalendar, ServiceException,
    decode_exceptions, decode_services, service_days,
};

const MAGIC: &str = "TSCH";
const FORMAT_VERSION: u32 = 1;
const HEADER_BYTES: usize = 44;
const PATTERN_BYTES: usize = 12;
const LANE_BYTES: usize = 12;

/// A window of departures from the first stop: `end` is the window's last train; headway 0 is one train.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Band {
    pub(crate) start: f64,
    pub(crate) end: f64,
    pub(crate) headway: f64,
}

struct Lane {
    pattern: usize,
    service: usize,
    bands: Vec<Band>,
}

struct Pattern {
    lane_id: u32,
    // Seconds from the first stop's departure to each stop.
    offsets: Vec<f64>,
}

/// One dated TSCH record.
pub struct TransitRecord {
    first_day: u32,
    last_day: u32,
    services: Vec<ServiceCalendar>,
    exceptions: Vec<ServiceException>,
    patterns: Vec<Pattern>,
    lanes: Vec<Lane>,
}

impl DatedRecord for TransitRecord {
    fn first_day(&self) -> u32 {
        self.first_day
    }

    fn last_day(&self) -> u32 {
        self.last_day
    }

    fn decode_at(bytes: &[u8], offset: usize) -> Result<(Self, usize), DecodeError> {
        let reader = Reader::new(bytes, "transit schedule");
        reader.magic(offset, MAGIC)?;
        check_version(
            "transit schedule",
            u32::from(reader.u16(offset + 4)?),
            FORMAT_VERSION,
        )?;
        let first_day = reader.u32(offset + 8)?;
        let last_day = reader.u32(offset + 12)?;
        let service_count = reader.usize(offset + 16)?;
        let exception_count = reader.usize(offset + 20)?;
        let pattern_count = reader.usize(offset + 24)?;
        let lane_count = reader.usize(offset + 28)?;
        let band_bytes = reader.usize(offset + 32)?;
        let offset_bytes = reader.usize(offset + 36)?;
        let record_bytes = reader.usize(offset + 40)?;

        let service_offset = offset + HEADER_BYTES;
        let services = decode_services(&reader, service_offset, service_count)?;
        let exception_offset = service_offset + service_count * SERVICE_BYTES;
        let exceptions = decode_exceptions(&reader, exception_offset, exception_count)?;
        let pattern_offset = exception_offset + exception_count * EXCEPTION_BYTES;
        let lane_offset = pattern_offset + pattern_count * PATTERN_BYTES;
        let band_offset = lane_offset + lane_count * LANE_BYTES;
        let blob_offset = band_offset + band_bytes;
        if blob_offset + offset_bytes > offset + record_bytes {
            return Err(DecodeError::Invalid(
                "transit schedule blobs overrun the record".to_owned(),
            ));
        }

        let mut patterns = Vec::with_capacity(pattern_count);
        for index in 0..pattern_count {
            let record = pattern_offset + index * PATTERN_BYTES;
            let stop_count = reader.u16(record + 4)?;
            let mut cursor = blob_offset + reader.usize(record + 8)?;
            let mut at = 0_u64;
            let mut offsets = Vec::with_capacity(usize::from(stop_count));
            for _ in 0..stop_count {
                at += reader.unsigned_varint(&mut cursor)?;
                offsets.push(at as f64);
            }
            patterns.push(Pattern {
                lane_id: reader.u32(record)?,
                offsets,
            });
        }

        let mut lanes = Vec::with_capacity(lane_count);
        for index in 0..lane_count {
            let record = lane_offset + index * LANE_BYTES;
            let count = reader.u16(record + 4)?;
            let mut cursor = band_offset + reader.usize(record + 8)?;
            let mut start = 0_u64;
            let mut bands = Vec::with_capacity(usize::from(count));
            for _ in 0..count {
                start += reader.unsigned_varint(&mut cursor)?;
                let span = reader.unsigned_varint(&mut cursor)?;
                bands.push(Band {
                    start: start as f64,
                    end: (start + span) as f64,
                    headway: reader.unsigned_varint(&mut cursor)? as f64,
                });
            }
            lanes.push(Lane {
                pattern: usize::from(reader.u16(record)?),
                service: usize::from(reader.u16(record + 2)?),
                bands,
            });
        }

        let record = Self {
            first_day,
            last_day,
            services,
            exceptions,
            patterns,
            lanes,
        };
        Ok((record, offset + record_bytes))
    }
}

/// A city's train timetable files.
pub type TransitSchedule = ScheduleFiles<TransitRecord>;

impl TransitSchedule {
    /// Decodes `transit-schedule/<city>.bin` and, if the caller has it, `<city>-past.bin`.
    pub fn from_bytes(current: &[u8], past: Option<&[u8]>) -> Result<Self, DecodeError> {
        Self::decode(current, past)
    }

    /// The day's timetable around the departure, or None for a day before any record.
    pub fn timetable(&self, clock: &LocalClock) -> Option<TransitTimetable> {
        self.record_for(clock.shifted_day(0))
            .map(|record| TransitTimetable::resolve(record, clock))
    }
}

/// The next train after `at`; `end` is a departure too, since the grid can land short of the last train.
fn next_in_band(band: &Band, at: f64) -> Option<f64> {
    if at <= band.start {
        Some(band.start)
    } else if at > band.end || band.headway <= 0.0 {
        None
    } else {
        let grid = band.start + ((at - band.start) / band.headway).ceil() * band.headway;
        Some(if grid <= band.end { grid } else { band.end })
    }
}

pub(crate) struct ResolvedLane {
    pub(crate) offsets: Vec<f64>,
    // Over the three service days, sorted by start.
    pub(crate) bands: Vec<Band>,
}

/// A train caught: when it leaves this stop and how long the platform wait is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Departure {
    /// Seconds from midnight of the routed day.
    pub departure: f64,
    /// Seconds on the platform.
    pub wait: f64,
}

/// One departure's trains, as seconds from midnight of the routed day.
pub struct TransitTimetable {
    pub(crate) departure_seconds_of_day: f64,
    pub(crate) covered: HashSet<u32>,
    pub(crate) lanes: HashMap<u32, ResolvedLane>,
}

impl TransitTimetable {
    fn resolve(record: &TransitRecord, clock: &LocalClock) -> Self {
        let days = service_days(&record.services, &record.exceptions, clock);
        let mut bands_of: HashMap<u32, Vec<Band>> = HashMap::new();
        for lane in &record.lanes {
            let Some(pattern) = record.patterns.get(lane.pattern) else {
                continue;
            };
            for day in &days {
                if !day.services.contains(&lane.service) {
                    continue;
                }
                bands_of
                    .entry(pattern.lane_id)
                    .or_default()
                    .extend(lane.bands.iter().map(|band| Band {
                        start: band.start + day.offset,
                        end: band.end + day.offset,
                        headway: band.headway,
                    }));
            }
        }
        let mut lanes = HashMap::new();
        for pattern in &record.patterns {
            if let Some(bands) = bands_of.get_mut(&pattern.lane_id) {
                // Stable, as Array.prototype.sort is; a later pattern with the same lane id wins.
                bands.sort_by(|left, right| left.start.total_cmp(&right.start));
                lanes.insert(
                    pattern.lane_id,
                    ResolvedLane {
                        offsets: pattern.offsets.clone(),
                        bands: bands.clone(),
                    },
                );
            }
        }
        Self {
            departure_seconds_of_day: f64::from(clock.seconds_of_day),
            covered: record
                .patterns
                .iter()
                .map(|pattern| pattern.lane_id)
                .collect(),
            lanes,
        }
    }

    /// Whether the record names this lane at all; a weekend-only lane is covered on a Wednesday.
    pub fn covers(&self, lane: u32) -> bool {
        self.covered.contains(&lane)
    }

    /// The next train from a stop after `elapsed_seconds` of walking, or None once the last has gone.
    pub fn board(&self, lane: u32, stop_index: usize, elapsed_seconds: f64) -> Option<Departure> {
        let lane = self.lanes.get(&lane)?;
        let offset = *lane.offsets.get(stop_index)?;
        let wall = self.departure_seconds_of_day + elapsed_seconds;
        // Bands are the first stop's departures, so the stop's offset comes off the clock and back on.
        let wanted = wall - offset;
        let mut best: Option<f64> = None;
        for band in &lane.bands {
            if best.is_some_and(|best| band.start > best) {
                break;
            }
            if let Some(departure) = next_in_band(band, wanted)
                && best.is_none_or(|best| departure < best)
            {
                best = Some(departure);
            }
        }
        best.map(|best| Departure {
            departure: best + offset,
            wait: best + offset - wall,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_step_on_their_grid_and_end_on_the_last_train() {
        let band = Band {
            start: 100.0,
            end: 250.0,
            headway: 60.0,
        };
        assert_eq!(next_in_band(&band, 50.0), Some(100.0));
        assert_eq!(next_in_band(&band, 101.0), Some(160.0));
        assert_eq!(next_in_band(&band, 221.0), Some(250.0));
        assert_eq!(next_in_band(&band, 251.0), None);
    }
}
