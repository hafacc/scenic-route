//! What FSCH and TSCH share: the GTFS calendar tables and the dated record files; a port of
//! web/src/routing/schedule-days.ts and schedule-records.ts.

use std::collections::{BTreeSet, HashMap};

use crate::bytes::Reader;
use crate::calendar::{LocalClock, day_number, days_of_number, weekday_bit};
use crate::error::DecodeError;

const SECONDS_PER_DAY: f64 = 86_400.0;
const EXCEPTION_ADDED: u8 = 1;
const FALLBACK_SAMPLES: usize = 6;
/// A service record's bytes: u32 start, u32 end, u8 mask, padded to 4.
pub(crate) const SERVICE_BYTES: usize = 12;
/// An exception record's bytes: u32 day, u16 service, u8 type, padded to 4.
pub(crate) const EXCEPTION_BYTES: usize = 8;

/// One GTFS calendar row.
#[derive(Clone, Debug)]
pub struct ServiceCalendar {
    /// Bit 0 Monday through bit 6 Sunday.
    pub mask: u8,
    /// YYYYMMDD.
    pub start_day: u32,
    /// YYYYMMDD; 0 for a service written entirely as exceptions.
    pub end_day: u32,
}

/// One GTFS calendar_dates row.
#[derive(Clone, Debug)]
pub struct ServiceException {
    /// YYYYMMDD.
    pub day: u32,
    /// An index into the service table.
    pub service: usize,
    /// 1 added, 2 removed.
    pub kind: u8,
}

pub(crate) fn decode_services(
    reader: &Reader,
    offset: usize,
    count: usize,
) -> Result<Vec<ServiceCalendar>, DecodeError> {
    (0..count)
        .map(|index| {
            let record = offset + index * SERVICE_BYTES;
            Ok(ServiceCalendar {
                start_day: reader.u32(record)?,
                end_day: reader.u32(record + 4)?,
                mask: reader.u8(record + 8)?,
            })
        })
        .collect()
}

pub(crate) fn decode_exceptions(
    reader: &Reader,
    offset: usize,
    count: usize,
) -> Result<Vec<ServiceException>, DecodeError> {
    (0..count)
        .map(|index| {
            let record = offset + index * EXCEPTION_BYTES;
            Ok(ServiceException {
                day: reader.u32(record)?,
                service: usize::from(reader.u16(record + 4)?),
                kind: reader.u8(record + 6)?,
            })
        })
        .collect()
}

// A calendar_dates row applies whatever the range says.
fn active_on(service: &ServiceCalendar, rows: Option<&HashMap<u32, u8>>, day: u32) -> bool {
    match rows.and_then(|rows| rows.get(&day)) {
        Some(&kind) => kind == EXCEPTION_ADDED,
        None => {
            service.start_day <= day
                && day <= service.end_day
                && (service.mask & (1 << weekday_bit(day))) != 0
        }
    }
}

// A service written entirely as exceptions is covered only by those rows; None covers nothing.
fn coverage_end(service: &ServiceCalendar, rows: Option<&HashMap<u32, u8>>) -> Option<u32> {
    let mut end = (service.end_day != 0).then_some(service.end_day);
    if let Some(rows) = rows {
        for &day in rows.keys() {
            end = Some(end.map_or(day, |end| end.max(day)));
        }
    }
    end
}

// Never before the feed's first day, so special-week rows are outvoted by ordinary weeks inside it.
fn fallback_days(end: Option<u32>, feed_start: Option<u32>, day: u32) -> Vec<u32> {
    let Some(end) = end else {
        return Vec::new();
    };
    let mut cursor = days_of_number(end) - i64::from((weekday_bit(end) + 7 - weekday_bit(day)) % 7);
    let mut days = Vec::new();
    while days.len() < FALLBACK_SAMPLES {
        let candidate = day_number(cursor);
        if feed_start.is_none_or(|start| candidate < start) {
            break;
        }
        days.push(candidate);
        cursor -= 7;
    }
    days
}

/// The services running on a day; past a service's own calendar, a vote over its last six covered
/// same-weekdays.
pub fn services_on(
    services: &[ServiceCalendar],
    exceptions: &[ServiceException],
    day: u32,
) -> BTreeSet<usize> {
    let mut by_service: HashMap<usize, HashMap<u32, u8>> = HashMap::new();
    for exception in exceptions {
        by_service
            .entry(exception.service)
            .or_default()
            .insert(exception.day, exception.kind);
    }
    // An infinite start (no ranged service) stops every fallback walk at once.
    let feed_start = services
        .iter()
        .filter(|service| service.end_day != 0)
        .map(|service| service.start_day)
        .min();
    let mut active = BTreeSet::new();
    for (index, service) in services.iter().enumerate() {
        let rows = by_service.get(&index);
        let end = coverage_end(service, rows);
        if end.is_some_and(|end| day <= end) {
            if active_on(service, rows, day) {
                active.insert(index);
            }
            continue;
        }
        let sampled = fallback_days(end, feed_start, day);
        let ran = sampled
            .iter()
            .filter(|&&sample| active_on(service, rows, sample))
            .count();
        // Walked most recent first, so a tie goes to the most recent covered day.
        let majority = 2 * ran > sampled.len()
            || (2 * ran == sampled.len()
                && !sampled.is_empty()
                && active_on(service, rows, sampled[0]));
        if majority {
            active.insert(index);
        }
    }
    active
}

/// One of the three service days around the departure.
pub(crate) struct ServiceDay {
    /// Seconds from midnight of the routed day to midnight of this one.
    pub offset: f64,
    pub services: BTreeSet<usize>,
}

/// Yesterday, today and tomorrow, since walks start near midnight and GTFS writes 25:10.
pub(crate) fn service_days(
    services: &[ServiceCalendar],
    exceptions: &[ServiceException],
    clock: &LocalClock,
) -> Vec<ServiceDay> {
    [-1_i64, 0, 1]
        .into_iter()
        .map(|offset| ServiceDay {
            offset: offset as f64 * SECONDS_PER_DAY,
            services: services_on(services, exceptions, clock.shifted_day(offset)),
        })
        .collect()
}

/// A record's dated span; `last_day` is 0 while it is the record in effect.
pub trait DatedRecord: Sized {
    fn first_day(&self) -> u32;
    fn last_day(&self) -> u32;
    /// Decodes the record at `offset`, returning it and the next record's offset.
    fn decode_at(bytes: &[u8], offset: usize) -> Result<(Self, usize), DecodeError>;
}

/// A feed's `<id>.bin` (the record in effect) and, optionally, `<id>-past.bin` (every superseded one).
pub struct ScheduleFiles<Record> {
    current: Record,
    past: Vec<Record>,
}

impl<Record: DatedRecord> ScheduleFiles<Record> {
    /// Decodes the current file and, when the caller has it, the past file.
    pub(crate) fn decode(current: &[u8], past: Option<&[u8]>) -> Result<Self, DecodeError> {
        let (current, _) = Record::decode_at(current, 0)?;
        let mut records = Vec::new();
        if let Some(bytes) = past {
            let mut offset = 0;
            while offset < bytes.len() {
                let (record, next) = Record::decode_at(bytes, offset)?;
                if next <= offset {
                    return Err(DecodeError::Invalid(
                        "a schedule record has no length".to_owned(),
                    ));
                }
                records.push(record);
                offset = next;
            }
        }
        Ok(Self {
            current,
            past: records,
        })
    }

    /// Whether a departure's day comes before the current record, so only the past file has it.
    pub fn needs_past(&self, clock: &LocalClock) -> bool {
        clock.shifted_day(0) < self.current.first_day()
    }

    /// The record covering a YYYYMMDD day, if any.
    pub(crate) fn record_for(&self, day: u32) -> Option<&Record> {
        if day >= self.current.first_day() {
            Some(&self.current)
        } else {
            self.past
                .iter()
                .find(|record| record.first_day() <= day && day <= record.last_day())
        }
    }
}
