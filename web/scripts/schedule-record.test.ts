import { expect, test } from "bun:test";
import { mkdtemp, readFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  decodeExceptions,
  decodeServices,
  SERVICE_BYTES,
  servicesOn,
} from "../src/routing/schedule-days";
import type { GtfsFeed } from "./gtfs";
import {
  carryForward,
  closeEndedServices,
  collectServices,
  dayNumber,
  dayString,
  EXCEPTION_ADDED,
  EXCEPTION_REMOVED,
  type Exception,
  encodeExceptions,
  encodeServices,
  type LaneSchedule,
  localDay,
  previousDay,
  publishRecord,
  readRecords,
  type Service,
  type ServiceLane,
} from "./schedule-record";

const HEADER_BYTES = 16;

// The publisher reads only the day range at bytes 8 and 12.
function record(firstDay: number, body: string): Uint8Array {
  const bytes = new Uint8Array(HEADER_BYTES + body.length);
  const view = new DataView(bytes.buffer);
  view.setUint32(8, firstDay, true);
  bytes.set(new TextEncoder().encode(body), HEADER_BYTES);
  return bytes;
}

function rangeOf(bytes: Uint8Array, offset = 0): [number, number] {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  return [view.getUint32(offset + 8, true), view.getUint32(offset + 12, true)];
}

async function publish(
  directory: string,
  day: number,
  body: string,
): Promise<{ changed: boolean; firstDay: number }> {
  const { changed, firstDay } = await publishRecord({
    directory,
    cityId: "city",
    candidate: record(day, body),
    headerBytes: HEADER_BYTES,
    today: day,
    label: "test",
  });
  return { changed, firstDay };
}

async function read(path: string): Promise<Uint8Array | null> {
  try {
    return new Uint8Array(await readFile(path));
  } catch {
    return null;
  }
}

test("the calendar tables read back as what was written", () => {
  const services = [
    {
      key: "mta:weekday",
      mask: 0b0011111,
      startDay: 20_260_101,
      endDay: 20_261_231,
    },
    {
      key: "mta:sunday",
      mask: 0b1000000,
      startDay: 20_260_105,
      endDay: 20_260_704,
    },
  ];
  const exceptions = [
    { serviceKey: "mta:sunday", day: 20_260_704, type: EXCEPTION_ADDED },
    { serviceKey: "mta:weekday", day: 20_261_225, type: EXCEPTION_REMOVED },
  ];
  const index = new Map(services.map((service, at) => [service.key, at]));
  const table = encodeServices(services);
  const exceptionTable = encodeExceptions(exceptions, index);
  expect(table.length).toBe(services.length * SERVICE_BYTES);

  const view = (bytes: Uint8Array): DataView =>
    new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  expect(decodeServices(view(table), 0, services.length)).toEqual(
    services.map(({ mask, startDay, endDay }) => ({ mask, startDay, endDay })),
  );
  expect(decodeExceptions(view(exceptionTable), 0, exceptions.length)).toEqual([
    { day: 20_260_704, service: 1, type: EXCEPTION_ADDED },
    { day: 20_261_225, service: 0, type: EXCEPTION_REMOVED },
  ]);
});

test("a day is a number that orders like a date", () => {
  expect(dayNumber("2026-09-04")).toBe(20260904);
  expect(dayString(20260904)).toBe("2026-09-04");
  expect(previousDay(20260901)).toBe(20260831);
  expect(previousDay(20260101)).toBe(20251231);
  expect(localDay(new Date(2026, 8, 4, 23, 30))).toBe("2026-09-04");
});

test("an unchanged feed keeps the standing record, day and all", async () => {
  const directory = await mkdtemp(join(tmpdir(), "schedule-"));
  expect(await publish(directory, 20260901, "one")).toEqual({
    changed: true,
    firstDay: 20260901,
  });
  // The record must not move, or every day would be a commit.
  expect(await publish(directory, 20260908, "one")).toEqual({
    changed: false,
    firstDay: 20260901,
  });
  expect(await read(join(directory, "city-past.bin"))).toBeNull();
});

test("a changed feed retires the standing record the day before", async () => {
  const directory = await mkdtemp(join(tmpdir(), "schedule-"));
  await publish(directory, 20260901, "one");
  expect(await publish(directory, 20260908, "two")).toEqual({
    changed: true,
    firstDay: 20260908,
  });

  const current = await read(join(directory, "city.bin"));
  const past = await read(join(directory, "city-past.bin"));
  expect(rangeOf(current ?? new Uint8Array())).toEqual([20260908, 0]);
  expect(rangeOf(past ?? new Uint8Array())).toEqual([20260901, 20260907]);
});

test("a second change on the same day replaces it in place", async () => {
  const directory = await mkdtemp(join(tmpdir(), "schedule-"));
  await publish(directory, 20260901, "one");
  await publish(directory, 20260901, "two");
  // Closing a record that covered no completed day would append a range no day can match.
  expect(await read(join(directory, "city-past.bin"))).toBeNull();
  expect(
    rangeOf((await read(join(directory, "city.bin"))) ?? new Uint8Array()),
  ).toEqual([20260901, 0]);
});

function calendarFeed(): GtfsFeed {
  return {
    routes: [],
    trips: [],
    stops: [],
    stopTimes: [],
    calendar: [
      {
        service_id: "weekday",
        monday: "1",
        tuesday: "1",
        wednesday: "1",
        thursday: "1",
        friday: "1",
        saturday: "0",
        sunday: "0",
        start_date: "20260101",
        end_date: "20261231",
      },
      {
        service_id: "unused",
        monday: "1",
        tuesday: "0",
        wednesday: "0",
        thursday: "0",
        friday: "0",
        saturday: "0",
        sunday: "0",
        start_date: "20260101",
        end_date: "20261231",
      },
    ],
    calendarDates: [
      { service_id: "holiday", date: "20260904", exception_type: "1" },
      { service_id: "weekday", date: "20260904", exception_type: "2" },
      { service_id: "unused", date: "20260904", exception_type: "1" },
    ],
    shapes: [],
    frequencies: [],
    transfers: [],
  };
}

test("only the services a timetable uses are published", () => {
  const { services, exceptions } = collectServices(
    [{ feedId: "f", feed: calendarFeed() }],
    new Set(["f:weekday", "f:holiday"]),
  );
  expect(services.map((service) => service.key)).toEqual([
    "f:holiday",
    "f:weekday",
  ]);
  // A service named only by calendar_dates runs only on its exception days.
  expect(services[0]).toEqual({
    key: "f:holiday",
    mask: 0,
    startDay: 0,
    endDay: 0,
  });
  expect(services[1].mask).toBe(0b0011111);
  expect(exceptions).toEqual([
    { serviceKey: "f:holiday", day: 20260904, type: 1 },
    { serviceKey: "f:weekday", day: 20260904, type: 2 },
  ]);
});

const WEEKDAYS = 0b0011111;
const SATURDAYS = 0b0100000;

function service(
  key: string,
  mask: number,
  startDay: number,
  endDay: number,
): Service {
  return { key, mask, startDay, endDay };
}

function exception(serviceKey: string, day: number, type: number): Exception {
  return { serviceKey, day, type };
}

function daysOf(
  exceptions: readonly Exception[],
  serviceKey: string,
  type: number,
): number[] {
  return exceptions
    .filter((row) => row.serviceKey === serviceKey && row.type === type)
    .map(({ day }) => day);
}

function tableView(bytes: Uint8Array): DataView {
  return new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
}

// MetroLink-shaped: a weekday period ending Friday, the next starting Monday, both of one feed.
const PERIODS: Service[] = [
  service("m:326-T1", WEEKDAYS, 20261125, 20261127),
  service("m:330-T1", WEEKDAYS, 20261130, 20261204),
];

test("a period its feed goes on without is removed for the six weeks the client votes over", () => {
  const holiday = exception("m:326-T1", 20261126, EXCEPTION_REMOVED);
  const closed = closeEndedServices(PERIODS, [holiday]);
  const removed = daysOf(closed, "m:326-T1", EXCEPTION_REMOVED);
  expect(removed.slice(0, 3)).toEqual([20261126, 20261130, 20261201]);
  expect(removed).toHaveLength(1 + 6 * 5);
  expect(removed.at(-1)).toBe(20270108);
  expect(daysOf(closed, "m:330-T1", EXCEPTION_REMOVED)).toEqual([]);

  const services = decodeServices(
    tableView(encodeServices(PERIODS)),
    0,
    PERIODS.length,
  );
  const index = new Map(PERIODS.map(({ key }, at) => [key, at]));
  const exceptions = decodeExceptions(
    tableView(encodeExceptions(closed, index)),
    0,
    closed.length,
  );
  for (const day of [20261202, 20261204, 20261211, 20270115]) {
    expect(servicesOn(services, exceptions, day)).toEqual(new Set([1]));
  }
});

test("a service that ends with nothing following is closed while its feed goes on", () => {
  const closed = closeEndedServices(
    [
      service("f:weekday", WEEKDAYS, 20260803, 20261231),
      service("f:summer", SATURDAYS, 20260801, 20260926),
      service("f:once", 0, 0, 0),
    ],
    [exception("f:once", 20261104, EXCEPTION_ADDED)],
  );
  expect(daysOf(closed, "f:summer", EXCEPTION_REMOVED)).toEqual([
    20261003, 20261010, 20261017, 20261024, 20261031, 20261107,
  ]);
  expect(daysOf(closed, "f:once", EXCEPTION_REMOVED)[0]).toBe(20261111);
});

test("a feed that runs out leaves its last services to the client's vote", () => {
  const last: Service[] = [
    service("m:330-T1", WEEKDAYS, 20261130, 20261204),
    service("m:330-T2", SATURDAYS, 20261205, 20261205),
    // Another feed's calendar says nothing about this one's.
    service("x:weekday", WEEKDAYS, 20261207, 20270226),
  ];
  expect(closeEndedServices(last, [])).toEqual([]);
});

test("a service too new to win the client's vote is added past its feed's end", () => {
  // Muni-shaped: weekdays listed one by one, the current ones for only the last two weeks.
  const days = (from: number, count: number): number[] =>
    Array.from({ length: count }, (_, index) => from + 7 * index);
  const closed = closeEndedServices(
    [
      service("f:june", 0, 0, 0),
      service("f:august", 0, 0, 0),
      service("f:saturday", SATURDAYS, 20260704, 20260829),
    ],
    [
      ...days(20260703, 5).map((day) => exception("f:june", day, 1)),
      exception("f:august", 20260821, EXCEPTION_ADDED),
      exception("f:august", 20260828, EXCEPTION_ADDED),
    ],
  );
  expect(daysOf(closed, "f:august", EXCEPTION_ADDED)).toEqual([
    20260821, 20260828, 20260904, 20260911, 20260918, 20260925, 20261002,
    20261009,
  ]);
  expect(daysOf(closed, "f:saturday", EXCEPTION_ADDED)).toEqual([]);
});

interface RouteLane extends ServiceLane {
  route: string;
}

function schedule(
  services: Service[],
  exceptions: Exception[] = [],
  route = "Green",
): LaneSchedule<RouteLane> {
  return {
    services,
    exceptions,
    lanes: services.map(({ key }) => ({ serviceKey: key, route })),
  };
}

// As the job runs it: `previous` newest first, then every ended service closed.
function publishSchedule(
  published: LaneSchedule<RouteLane>,
  previous: LaneSchedule<RouteLane>[],
  today: number,
): LaneSchedule<RouteLane> {
  const { lanes, services, exceptions } = carryForward(
    published,
    { records: previous, today },
    ({ route }) => route,
  );
  return {
    lanes,
    services,
    exceptions: closeEndedServices(services, exceptions),
  };
}

function runs(
  { services, exceptions }: LaneSchedule<RouteLane>,
  day: number,
): string[] {
  const text = dayString(day);
  const bit = (new Date(`${text}T00:00:00Z`).getUTCDay() + 6) % 7;
  return services
    .filter(({ key, mask, startDay, endDay }) => {
      const row = exceptions.find(
        (found) => found.serviceKey === key && found.day === day,
      );
      return row
        ? row.type === EXCEPTION_ADDED
        : startDay <= day && day <= endDay && (mask & (1 << bit)) !== 0;
    })
    .map(({ key }) => key);
}

// BART's, December 2026: the feed dropped the running timetable weeks before the next began.
const RUNNING = schedule(
  [
    service("b:1", WEEKDAYS, 20260810, 20270108),
    service("b:2", SATURDAYS, 20260815, 20270109),
  ],
  [exception("b:1", 20270101, EXCEPTION_REMOVED)],
);
const EARLY = schedule([
  service("b:next-weekday", WEEKDAYS, 20270111, 20270806),
  service("b:next-saturday", SATURDAYS, 20270116, 20270807),
]);

test("a replacement published early leaves no gap and, once started, no overlap", () => {
  const published = publishSchedule(EARLY, [RUNNING], 20261223);
  expect(runs(published, 20261223)).toEqual(["b:~0000"]);
  expect(runs(published, 20261226)).toEqual(["b:~0001"]);
  // The holiday the running timetable had is kept.
  expect(runs(published, 20270101)).toEqual([]);
  expect(runs(published, 20270108)).toEqual(["b:~0000"]);
  expect(runs(published, 20270109)).toEqual(["b:~0001"]);
  expect(runs(published, 20270111)).toEqual(["b:next-weekday"]);
  expect(runs(published, 20270116)).toEqual(["b:next-saturday"]);
  expect(published.lanes).toHaveLength(4);
});

test("a replacement that starts before the old calendar ends cuts it short", () => {
  const sooner = schedule([
    service("b:next-weekday", WEEKDAYS, 20270104, 20270806),
    service("b:next-saturday", SATURDAYS, 20270102, 20270807),
  ]);
  const published = publishSchedule(sooner, [RUNNING], 20261223);
  expect(runs(published, 20261231)).toEqual(["b:~0000"]);
  expect(runs(published, 20270104)).toEqual(["b:next-weekday"]);
  expect(runs(published, 20270102)).toEqual(["b:next-saturday"]);
});

test("a gap already published is filled from the timetable before it", () => {
  const published = publishSchedule(EARLY, [EARLY, RUNNING], 20261228);
  expect(runs(published, 20261228)).toEqual(["b:~0000"]);
});

test("carrying a carried service again changes nothing", () => {
  const first = publishSchedule(EARLY, [RUNNING], 20261223);
  expect(publishSchedule(EARLY, [first, RUNNING], 20261229)).toEqual(first);
  // With the replacement started, nothing is left to carry.
  expect(publishSchedule(EARLY, [first, RUNNING], 20270111).services).toEqual(
    publishSchedule(EARLY, [], 20270111).services,
  );
});

test("with no calendar for the days between, what ran last goes on", () => {
  const ended = schedule([service("b:1", WEEKDAYS, 20260810, 20261224)]);
  const fromPrevious = publishSchedule(EARLY, [ended], 20261223);
  expect(runs(fromPrevious, 20261229)).toEqual(["b:~0000"]);
  expect(runs(fromPrevious, 20270111)).toEqual(["b:next-weekday"]);

  const both = schedule([...ended.services, ...EARLY.services]);
  const fromFeed = publishSchedule(both, [], 20261223);
  expect(runs(fromFeed, 20261229)).toEqual(["b:1"]);
  expect(runs(fromFeed, 20270111)).toEqual(["b:next-weekday"]);
});

test("one route's early replacement is carried while the others run", () => {
  const blue = schedule(
    [service("b:blue", WEEKDAYS, 20260810, 20270806)],
    [],
    "Blue",
  );
  const join = (
    left: LaneSchedule<RouteLane>,
    right: LaneSchedule<RouteLane>,
  ): LaneSchedule<RouteLane> => ({
    lanes: [...left.lanes, ...right.lanes],
    services: [...left.services, ...right.services],
    exceptions: [...left.exceptions, ...right.exceptions],
  });
  const before = join(blue, RUNNING);
  const early = publishSchedule(join(blue, EARLY), [before], 20261223);
  expect(runs(early, 20261223)).toEqual(["b:blue", "b:~0000"]);
  // A route the feed no longer has at all has ended.
  const ended = publishSchedule(blue, [before], 20261223);
  expect(ended.services.map(({ key }) => key)).toEqual(["b:blue"]);
});

test("published records are read back newest first", async () => {
  const directory = await mkdtemp(join(tmpdir(), "schedule-"));
  await publish(directory, 20260901, "one");
  await publish(directory, 20260908, "two");
  await publish(directory, 20260915, "six");
  const records = await readRecords(
    directory,
    "city",
    () => HEADER_BYTES + "one".length,
  );
  expect(records.map((bytes) => rangeOf(bytes)[0])).toEqual([
    20260915, 20260908, 20260901,
  ]);
});
