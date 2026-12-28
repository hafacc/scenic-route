// `<id>.bin` is the record in effect; `<id>-past.bin` appends every superseded one, never rewritten.

import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import type { GtfsFeed } from "./gtfs";

const FIRST_DAY_OFFSET = 8;
const LAST_DAY_OFFSET = 12;
export const CURRENT_LAST_DAY = 0; // a record's lastDay while it is the one in effect

// GTFS calendar_dates exception types.
export const EXCEPTION_ADDED = 1;
export const EXCEPTION_REMOVED = 2;

const WEEKDAY_COLUMNS = [
  "monday",
  "tuesday",
  "wednesday",
  "thursday",
  "friday",
  "saturday",
  "sunday",
] as const;

export interface Service {
  key: string; // `${feedId}:${serviceId}`
  mask: number; // bit 0 Monday .. bit 6 Sunday
  startDay: number; // YYYYMMDD
  endDay: number;
}

export interface Exception {
  serviceKey: string;
  day: number; // YYYYMMDD
  type: number;
}

// Read by crates/core/src/schedule.rs; each record padded to a multiple of four bytes.
export const SERVICE_BYTES = 12;
export const EXCEPTION_BYTES = 8;

export function encodeServices(services: readonly Service[]): Uint8Array {
  const table = new Uint8Array(services.length * SERVICE_BYTES);
  const view = new DataView(table.buffer);
  services.forEach((service, index) => {
    const record = index * SERVICE_BYTES;
    view.setUint32(record, service.startDay, true);
    view.setUint32(record + 4, service.endDay, true);
    view.setUint8(record + 8, service.mask);
  });
  return table;
}

// An exception whose service is not in `serviceIndex` is written against service 0.
export function encodeExceptions(
  exceptions: readonly Exception[],
  serviceIndex: ReadonlyMap<string, number>,
): Uint8Array {
  const table = new Uint8Array(exceptions.length * EXCEPTION_BYTES);
  const view = new DataView(table.buffer);
  exceptions.forEach((exception, index) => {
    const record = index * EXCEPTION_BYTES;
    view.setUint32(record, exception.day, true);
    view.setUint16(
      record + 4,
      serviceIndex.get(exception.serviceKey) ?? 0,
      true,
    );
    view.setUint8(record + 6, exception.type);
  });
  return table;
}

export function decodeServices(
  view: DataView,
  offset: number,
  keys: readonly string[],
): Service[] {
  return keys.map((key, index) => {
    const record = offset + index * SERVICE_BYTES;
    return {
      key,
      mask: view.getUint8(record + 8),
      startDay: view.getUint32(record, true),
      endDay: view.getUint32(record + 4, true),
    };
  });
}

export function decodeExceptions(
  view: DataView,
  offset: number,
  count: number,
  keys: readonly string[],
): Exception[] {
  return Array.from({ length: count }, (_, index) => {
    const record = offset + index * EXCEPTION_BYTES;
    return {
      serviceKey: keys[view.getUint16(record + 4, true)],
      day: view.getUint32(record, true),
      type: view.getUint8(record + 6),
    };
  });
}

export function dayNumber(day: string): number {
  return Number(day.replaceAll("-", ""));
}

export function dayString(day: number): string {
  const text = String(day);
  return `${text.slice(0, 4)}-${text.slice(4, 6)}-${text.slice(6, 8)}`;
}

// Local, not UTC: a run after 8pm ET would otherwise open the timetable on tomorrow's date.
export function localDay(date: Date): string {
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${date.getFullYear()}-${month}-${day}`;
}

const MS_PER_DAY = 24 * 60 * 60 * 1000;
const DAYS_PER_WEEK = 7;

// Days since the epoch, so days subtract and compare across months.
function ordinalOf(day: number): number {
  return (
    Date.UTC(
      Math.floor(day / 10000),
      (Math.floor(day / 100) % 100) - 1,
      day % 100,
    ) / MS_PER_DAY
  );
}

function dayOf(ordinal: number): number {
  return dayNumber(
    new Date(ordinal * MS_PER_DAY).toISOString().slice(0, "yyyy-mm-dd".length),
  );
}

// Bit 0 Monday; the epoch was a Thursday.
function weekdayBit(ordinal: number): number {
  return (ordinal + 3) % DAYS_PER_WEEK;
}

export function previousDay(day: number): number {
  return dayOf(ordinalOf(day) - 1);
}

function compareExceptions(left: Exception, right: Exception): number {
  return (
    left.day - right.day ||
    (left.serviceKey < right.serviceKey
      ? -1
      : left.serviceKey > right.serviceKey
        ? 1
        : 0) ||
    left.type - right.type
  );
}

function feedOf(serviceKey: string): string {
  return serviceKey.slice(0, serviceKey.indexOf(":"));
}

function groupBy<Item>(
  items: Iterable<Item>,
  keyOf: (item: Item) => string,
): Map<string, Item[]> {
  const groups = new Map<string, Item[]>();
  for (const item of items) {
    const group = groups.get(keyOf(item));
    if (group) {
      group.push(item);
    } else {
      groups.set(keyOf(item), [item]);
    }
  }
  return groups;
}

// A service's published calendar in day ordinals, without the client's past-the-end vote.
interface Calendar {
  service: Service;
  first: number;
  last: number;
  rows: Map<number, number>;
}

function calendarsOf(
  services: readonly Service[],
  exceptions: readonly Exception[],
): Calendar[] {
  const rowsOf = groupBy(exceptions, ({ serviceKey }) => serviceKey);
  return services.map((service) => ({
    service,
    first: service.mask === 0 ? 0 : ordinalOf(service.startDay),
    last: service.mask === 0 ? -1 : ordinalOf(service.endDay),
    rows: new Map(
      (rowsOf.get(service.key) ?? []).map(({ day, type }) => [
        ordinalOf(day),
        type,
      ]),
    ),
  }));
}

function inRange({ service, first, last }: Calendar, day: number): boolean {
  return (
    first <= day && day <= last && (service.mask & (1 << weekdayBit(day))) !== 0
  );
}

function runsOn(calendar: Calendar, day: number): boolean {
  const type = calendar.rows.get(day);
  return type === undefined ? inRange(calendar, day) : type === EXCEPTION_ADDED;
}

// Says anything about the day: a service removed for a holiday still covers it.
function covers(calendar: Calendar, day: number): boolean {
  return inRange(calendar, day) || calendar.rows.get(day) === EXCEPTION_ADDED;
}

function addedDays({ rows }: Calendar): number[] {
  return [...rows]
    .filter(([, type]) => type === EXCEPTION_ADDED)
    .map(([day]) => day);
}

function lastDayOf(calendar: Calendar): number {
  return Math.max(calendar.last, ...addedDays(calendar));
}

// A day these calendars skip but whose weekday they cover later on.
function isGap(calendars: readonly Calendar[], day: number): boolean {
  if (calendars.some((calendar) => covers(calendar, day))) {
    return false;
  } else {
    const end = Math.max(-1, ...calendars.map(lastDayOf));
    for (
      let later = day + DAYS_PER_WEEK;
      later <= end;
      later += DAYS_PER_WEEK
    ) {
      if (calendars.some((calendar) => covers(calendar, later))) {
        return true;
      }
    }
    return false;
  }
}

// Of the services covering a day, those that would run it were it no holiday.
function ordinaryOf(covering: readonly Calendar[], day: number): Calendar[] {
  const ordinary = covering.filter((calendar) => inRange(calendar, day));
  return ordinary.length > 0 ? ordinary : [...covering];
}

// What runs on the last covered day of this weekday.
function lastRunning(calendars: readonly Calendar[], day: number): Calendar[] {
  const start = Math.min(
    ...calendars.map(({ service, first, rows }) =>
      Math.min(service.mask === 0 ? Infinity : first, ...rows.keys()),
    ),
  );
  for (let past = day - DAYS_PER_WEEK; past >= start; past -= DAYS_PER_WEEK) {
    const covering = calendars.filter((calendar) => covers(calendar, past));
    if (covering.length > 0) {
      return ordinaryOf(covering, past);
    }
  }
  return [];
}

export interface ServiceLane {
  serviceKey: string;
}

export interface LaneSchedule<Lane extends ServiceLane> {
  lanes: Lane[];
  services: Service[];
  exceptions: Exception[];
}

export interface PublishedHistory<Lane extends ServiceLane> {
  records: readonly LaneSchedule<Lane>[]; // newest first
  today: number; // YYYYMMDD
}

interface ReadSchedule<Lane extends ServiceLane> {
  calendars: Calendar[];
  byFeed: Map<string, Calendar[]>;
  byRoute: Map<string, Calendar[]>;
  lanesOf: Map<string, Lane[]>;
}

function readSchedule<Lane extends ServiceLane>(
  { lanes, services, exceptions }: LaneSchedule<Lane>,
  routeOf: (lane: Lane) => string,
): ReadSchedule<Lane> {
  const calendars = calendarsOf(services, exceptions);
  const calendarOf = new Map(
    calendars.map((calendar) => [calendar.service.key, calendar]),
  );
  const byRoute = new Map<string, Calendar[]>();
  for (const [route, ridden] of groupBy(lanes, routeOf)) {
    const keys = new Set(ridden.map(({ serviceKey }) => serviceKey));
    byRoute.set(
      route,
      [...keys].flatMap((key) => calendarOf.get(key) ?? []),
    );
  }
  return {
    calendars,
    byFeed: groupBy(calendars, ({ service }) => feedOf(service.key)),
    byRoute,
    lanesOf: groupBy(lanes, ({ serviceKey }) => serviceKey),
  };
}

// The service cut down to `days` from `today` on. Its past stays as it was, so tomorrow's run copies
// the same bytes from today's record.
function carriedService(
  { service, first, last, rows }: Calendar,
  key: string,
  days: ReadonlySet<number>,
  today: number,
): { service: Service; exceptions: Exception[] } {
  const end = Math.max(...days);
  const ranged = service.mask !== 0 && first <= end;
  const carried: Calendar = {
    service: { key, mask: ranged ? service.mask : 0, startDay: 0, endDay: 0 },
    first: ranged ? first : 0,
    last: ranged ? Math.min(last, end) : -1,
    rows: new Map([...rows].filter(([day]) => day < today)),
  };
  if (ranged) {
    carried.service.startDay = service.startDay;
    carried.service.endDay = dayOf(carried.last);
  }
  for (let day = today; day <= end; day++) {
    if (days.has(day) !== inRange(carried, day)) {
      carried.rows.set(
        day,
        days.has(day) ? EXCEPTION_ADDED : EXCEPTION_REMOVED,
      );
    }
  }
  return {
    service: carried.service,
    exceptions: [...carried.rows].map(([day, type]) => ({
      serviceKey: key,
      day: dayOf(day),
      type,
    })),
  };
}

// Keeps what was running going until its replacement starts, since an agency may publish the next
// timetable, and drop the current one, weeks early (BART, December 2026). A gap is a day a feed or
// one of its routes skips but covers later. The newest record to cover that day fills it;
// where none does and the whole feed is silent, what ran last goes on.
export function carryForward<Lane extends ServiceLane>(
  published: LaneSchedule<Lane>,
  { records, today }: PublishedHistory<Lane>,
  routeName: (lane: Lane) => string,
): LaneSchedule<Lane> {
  const routeOf = (lane: Lane): string =>
    `${feedOf(lane.serviceKey)}:${routeName(lane)}`;
  const current = readSchedule(published, routeOf);
  const past = records.map((schedule) => readSchedule(schedule, routeOf));
  const routesOf = groupBy(current.byRoute.keys(), feedOf);
  const start = ordinalOf(today);
  const added: Exception[] = [];
  const carried = new Map<Calendar, Map<Lane, Set<number>>>();
  const carry = (
    calendar: Calendar,
    lanes: readonly Lane[],
    day: number,
  ): void => {
    const daysOf = carried.get(calendar) ?? new Map<Lane, Set<number>>();
    carried.set(calendar, daysOf);
    for (const lane of lanes) {
      const days = daysOf.get(lane) ?? new Set<number>();
      daysOf.set(lane, days.add(day));
    }
  };

  for (const [feed, calendars] of current.byFeed) {
    const end = Math.max(...calendars.map(lastDayOf));
    for (let day = start; day < end; day++) {
      if (isGap(calendars, day)) {
        const source = past.find(({ byFeed }) =>
          byFeed.get(feed)?.some((calendar) => covers(calendar, day)),
        );
        if (source) {
          for (const calendar of source.byFeed.get(feed) ?? []) {
            if (runsOn(calendar, day)) {
              carry(
                calendar,
                source.lanesOf.get(calendar.service.key) ?? [],
                day,
              );
            }
          }
        } else {
          for (const schedule of [current, ...past]) {
            const running = lastRunning(schedule.byFeed.get(feed) ?? [], day);
            for (const calendar of running) {
              const { key } = calendar.service;
              if (schedule === current) {
                added.push({
                  serviceKey: key,
                  day: dayOf(day),
                  type: EXCEPTION_ADDED,
                });
              } else {
                carry(calendar, schedule.lanesOf.get(key) ?? [], day);
              }
            }
            if (running.length > 0) {
              break;
            }
          }
        }
      } else {
        for (const route of routesOf.get(feed) ?? []) {
          if (!isGap(current.byRoute.get(route) ?? [], day)) {
            continue;
          }
          const source = past.find(({ byRoute }) =>
            byRoute.get(route)?.some((calendar) => covers(calendar, day)),
          );
          for (const calendar of source?.byRoute.get(route) ?? []) {
            if (runsOn(calendar, day)) {
              const lanes = source?.lanesOf.get(calendar.service.key) ?? [];
              carry(
                calendar,
                lanes.filter((lane) => routeOf(lane) === route),
                day,
              );
            }
          }
        }
      }
    }
  }

  const lanes = [...published.lanes];
  const services = [...published.services];
  const exceptions = [...published.exceptions, ...added];
  let count = 0;
  // In the source records' own order, so the copy a later run makes comes out in the same order.
  for (const calendar of past.flatMap((schedule) => schedule.calendars)) {
    const groups = groupBy(carried.get(calendar) ?? [], ([, days]) =>
      [...days].join(" "),
    );
    for (const group of groups.values()) {
      const [[, days]] = group;
      // "~" sorts after any id a feed uses.
      const key = `${feedOf(calendar.service.key)}:~${String(count).padStart(4, "0")}`;
      count += 1;
      const copy = carriedService(calendar, key, days, start);
      services.push(copy.service);
      exceptions.push(...copy.exceptions);
      lanes.push(...group.map(([lane]) => ({ ...lane, serviceKey: key })));
    }
  }
  return {
    lanes,
    services: services.sort((left, right) => (left.key < right.key ? -1 : 1)),
    exceptions: exceptions.sort(compareExceptions),
  };
}

// Whether a service runs on a day, one past its last row going by the last such weekday before it.
function runsAround(calendar: Calendar, day: number): boolean {
  const last = Math.max(calendar.last, ...calendar.rows.keys());
  const weeksPast = Math.max(0, Math.ceil((day - last) / DAYS_PER_WEEK));
  return runsOn(calendar, day - weeksPast * DAYS_PER_WEEK);
}

// Each line's departures over the days.
function lineDepartures<Lane extends ServiceLane>(
  { lanes, services, exceptions }: LaneSchedule<Lane>,
  days: readonly number[],
  lineOf: (lane: Lane) => string,
  departuresOf: (lane: Lane) => number,
): Map<string, number> {
  const daysOf = new Map(
    calendarsOf(services, exceptions).map((calendar) => [
      calendar.service.key,
      days.filter((day) => runsAround(calendar, day)).length,
    ]),
  );
  const departures = new Map<string, number>();
  for (const lane of lanes) {
    const count = departuresOf(lane) * (daysOf.get(lane.serviceKey) ?? 0);
    departures.set(lineOf(lane), (departures.get(lineOf(lane)) ?? 0) + count);
  }
  return departures;
}

export interface DatedSchedule<Lane extends ServiceLane> {
  firstDay: number; // YYYYMMDD
  schedule: LaneSchedule<Lane>;
}

// A renamed stop left MetroLink's Red line 5% of its trains and the California cable car 8%.
const STOPPED_SHARE = 0.25;

// The lines left with under a quarter of the departures they had in the week before `today`, by the
// records then in effect, newest first: a changed feed, since no holiday week drops that low.
export function stoppedLines<Lane extends ServiceLane>(
  published: LaneSchedule<Lane>,
  records: readonly DatedSchedule<Lane>[],
  today: number,
  lineOf: (lane: Lane) => string,
  departuresOf: (lane: Lane) => number,
): string[] {
  const start = ordinalOf(today);
  const week = Array.from({ length: DAYS_PER_WEEK }, (_, index) => index);
  const before = new Map<string, number>();
  for (const back of week) {
    const day = start - 1 - back;
    const record = records.find(({ firstDay }) => ordinalOf(firstDay) <= day);
    if (record) {
      for (const [line, count] of lineDepartures(
        record.schedule,
        [day],
        lineOf,
        departuresOf,
      )) {
        before.set(line, (before.get(line) ?? 0) + count);
      }
    }
  }
  const after = lineDepartures(
    published,
    week.map((ahead) => start + ahead),
    lineOf,
    departuresOf,
  );
  return [...before]
    .filter(([line, count]) => (after.get(line) ?? 0) < count * STOPPED_SHARE)
    .map(([line]) => line)
    .sort();
}

// The lanes with a service that runs on `today` or later.
export function lanesFrom<Lane extends ServiceLane>(
  { lanes, services, exceptions }: LaneSchedule<Lane>,
  today: number,
): Lane[] {
  const start = ordinalOf(today);
  const running = new Set(
    calendarsOf(services, exceptions)
      .filter((calendar) => lastDayOf(calendar) >= start)
      .map(({ service }) => service.key),
  );
  return lanes.filter(({ serviceKey }) => running.has(serviceKey));
}

// The client's past-the-end vote reads this many same weekdays, so rows on all of them decide it
// for good (FALLBACK_SAMPLES in crates/core/src/schedule.rs).
const VOTE_WEEKS = 6;

// The client's vote for a day past this service's calendar; a tie goes to the latest week.
function votedOn(calendar: Calendar, day: number, start: number): boolean {
  const ran: boolean[] = [];
  for (let week = 1; week <= VOTE_WEEKS; week++) {
    const past = day - week * DAYS_PER_WEEK;
    if (past >= start) {
      ran.push(runsOn(calendar, past));
    }
  }
  const votes = ran.filter((running) => running).length;
  return (
    2 * votes > ran.length || (2 * votes === ran.length && ran[0] === true)
  );
}

// Settles what the client's vote does past each service's end. A service its feed's calendar
// outlasts has ended, so it gets removed rows. One still running when its feed runs out goes on by
// the vote, or by added rows where it is too new to win one (Muni's, August 2026).
export function closeEndedServices(
  services: readonly Service[],
  exceptions: readonly Exception[],
): Exception[] {
  const added: Exception[] = [];
  const all = calendarsOf(services, exceptions);
  const start = Math.min(
    ...all
      .filter(({ service }) => service.mask !== 0)
      .map(({ first }) => first),
  );
  const byFeed = groupBy(all, ({ service }) => feedOf(service.key));
  for (const calendars of byFeed.values()) {
    const feedEnd = Math.max(...calendars.map(lastDayOf));
    const running: Calendar[] = [];
    for (const calendar of calendars) {
      const { service, rows } = calendar;
      const mask =
        service.mask ||
        addedDays(calendar).reduce(
          (bits, day) => bits | (1 << weekdayBit(day)),
          0,
        );
      const last = lastDayOf(calendar);
      const closed: number[] = [];
      for (
        let day = last + 1;
        day <= last + VOTE_WEEKS * DAYS_PER_WEEK;
        day++
      ) {
        if ((mask & (1 << weekdayBit(day))) !== 0) {
          closed.push(day);
        }
      }
      if (last < 0 || closed.length === 0) {
        continue;
      } else if (closed[0] > feedEnd) {
        running.push(calendar);
        continue;
      }
      for (const day of closed) {
        if (!rows.has(day)) {
          added.push({
            serviceKey: service.key,
            day: dayOf(day),
            type: EXCEPTION_REMOVED,
          });
        }
      }
    }
    for (let day = feedEnd + 1; day <= feedEnd + DAYS_PER_WEEK; day++) {
      if (running.some((calendar) => votedOn(calendar, day, start))) {
        continue;
      }
      const lastWeek = running.filter((calendar) =>
        covers(calendar, day - DAYS_PER_WEEK),
      );
      for (const { service, rows } of ordinaryOf(
        lastWeek,
        day - DAYS_PER_WEEK,
      )) {
        for (let week = 0; week < VOTE_WEEKS; week++) {
          const next = day + week * DAYS_PER_WEEK;
          if (!rows.has(next)) {
            added.push({
              serviceKey: service.key,
              day: dayOf(next),
              type: EXCEPTION_ADDED,
            });
          }
        }
      }
    }
  }
  return [...exceptions, ...added].sort(compareExceptions);
}

// A service only in calendar_dates gets a zero mask, so only its exception days turn it on.
export function collectServices(
  feeds: readonly { feedId: string; feed: GtfsFeed }[],
  usedServices: ReadonlySet<string>,
): { services: Service[]; exceptions: Exception[] } {
  const services = new Map<string, Service>();
  const exceptions: Exception[] = [];

  for (const { feedId, feed } of feeds) {
    for (const row of feed.calendar) {
      const key = `${feedId}:${row.service_id}`;
      if (!usedServices.has(key)) {
        continue;
      }
      let mask = 0;
      WEEKDAY_COLUMNS.forEach((column, bit) => {
        if (row[column] === "1") {
          mask |= 1 << bit;
        }
      });
      services.set(key, {
        key,
        mask,
        startDay: Number(row.start_date),
        endDay: Number(row.end_date),
      });
    }
    for (const row of feed.calendarDates) {
      const key = `${feedId}:${row.service_id}`;
      const day = Number(row.date);
      const type = Number(row.exception_type);
      if (
        !usedServices.has(key) ||
        !Number.isFinite(day) ||
        (type !== EXCEPTION_ADDED && type !== EXCEPTION_REMOVED)
      ) {
        continue;
      }
      exceptions.push({ serviceKey: key, day, type });
      if (!services.has(key)) {
        services.set(key, { key, mask: 0, startDay: 0, endDay: 0 });
      }
    }
  }

  exceptions.sort(compareExceptions);
  return {
    services: [...services.values()].sort((left, right) =>
      left.key < right.key ? -1 : 1,
    ),
    exceptions,
  };
}

// Skips the header, whose day range changes without the feeds changing.
function sameBody(
  left: Uint8Array,
  right: Uint8Array,
  headerBytes: number,
): boolean {
  const leftBody = left.subarray(headerBytes);
  const rightBody = right.subarray(headerBytes);
  return (
    leftBody.length === rightBody.length &&
    leftBody.every((byte, index) => byte === rightBody[index])
  );
}

async function readIfPresent(path: string): Promise<Uint8Array | null> {
  try {
    return new Uint8Array(await readFile(path));
  } catch {
    return null;
  }
}

// Every published record, newest first, for a run to carry services forward from.
export async function readRecords(
  directory: string,
  cityId: string,
  recordBytes: (view: DataView) => number,
): Promise<Uint8Array[]> {
  const records: Uint8Array[] = [];
  for (const name of [`${cityId}-past.bin`, `${cityId}.bin`]) {
    const bytes =
      (await readIfPresent(join(directory, name))) ?? new Uint8Array(0);
    let offset = 0;
    while (offset < bytes.length) {
      const length = recordBytes(
        new DataView(bytes.buffer, bytes.byteOffset + offset),
      );
      if (length <= 0) {
        throw new Error(`${name}: the record at byte ${offset} has no length`);
      }
      records.push(bytes.subarray(offset, offset + length));
      offset += length;
    }
  }
  return records.reverse();
}

export function firstDayOf(record: Uint8Array): number {
  return new DataView(
    record.buffer,
    record.byteOffset,
    record.byteLength,
  ).getUint32(FIRST_DAY_OFFSET, true);
}

export interface PublishedRecord {
  changed: boolean;
  firstDay: number;
  record: Uint8Array;
}

// Both formats keep the day range at header bytes 8 and 12; the superseded record closes yesterday.
export async function publishRecord(options: {
  directory: string;
  cityId: string;
  candidate: Uint8Array;
  headerBytes: number;
  today: number;
  label: string;
}): Promise<PublishedRecord> {
  const { directory, cityId, candidate, headerBytes, today, label } = options;
  const currentPath = join(directory, `${cityId}.bin`);
  const pastPath = join(directory, `${cityId}-past.bin`);
  const standing = await readIfPresent(currentPath);

  let record = candidate;
  let changed = true;
  if (standing && sameBody(standing, candidate, headerBytes)) {
    // Rewriting it with today's date would make every run a commit.
    record = standing;
    changed = false;
  } else if (standing) {
    const standingFirst = firstDayOf(standing);
    const closesOn = previousDay(today);
    if (standingFirst > closesOn) {
      // It took effect today, so closing it would append a backwards range no day can match.
      console.error(
        `${label}: replacing today's timetable in place (took effect ${dayString(standingFirst)})`,
      );
    } else {
      const closed = new Uint8Array(standing);
      new DataView(closed.buffer).setUint32(LAST_DAY_OFFSET, closesOn, true);
      const past = (await readIfPresent(pastPath)) ?? new Uint8Array(0);
      const appended = new Uint8Array(past.length + closed.length);
      appended.set(past, 0);
      appended.set(closed, past.length);
      await writeFile(pastPath, appended);
      console.error(
        `${label}: retired the timetable of ${dayString(standingFirst)}..${dayString(closesOn)}`,
      );
    }
  }

  await writeFile(currentPath, record);
  return { changed, firstDay: firstDayOf(record), record };
}
