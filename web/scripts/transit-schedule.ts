// Keyed by TRNS lane ids, since the daily job can't rebuild the graph; headway bands, not departures.

import { createHash } from "node:crypto";
import { mkdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import { parseArgs } from "node:util";
import { type Cursor, readUnsignedVarint } from "../src/tiles/varint";
import { toSeconds } from "./ferries";
import { writeVarint } from "./geometry";
import type { GtfsFeed } from "./gtfs";
import {
  CURRENT_LAST_DAY,
  carryForward,
  closeEndedServices,
  collectServices,
  type DatedSchedule,
  dayNumber,
  dayString,
  decodeExceptions,
  decodeServices,
  EXCEPTION_BYTES,
  type Exception,
  encodeExceptions,
  encodeServices,
  firstDayOf,
  type LaneSchedule,
  lanesFrom,
  localDay,
  type PublishedHistory,
  publishRecord,
  readRecords,
  SERVICE_BYTES,
  type Service,
  type ServiceLane,
  stoppedLines,
} from "./schedule-record";
import {
  buildTopology,
  decodeTopology,
  feedsOf,
  type LoadedFeed,
  loadFeeds,
  TRANSIT_CITIES,
  TRANSIT_DIR,
  type TransitTopology,
} from "./transit";

const PUBLIC_DIR = join(import.meta.dirname, "..", "public");
export const SCHEDULE_DIR = join(PUBLIC_DIR, "transit-schedule");

export const SCHEDULE_MAGIC = "TSCH";
export const SCHEDULE_FORMAT = 1;
const HEADER_BYTES = 44;
const RECORD_BYTES_OFFSET = 40;
const PATTERN_BYTES = 12;
const LANE_BYTES = 12;

// Measured on 2026 feeds: modeled departures average 20 s off the real ones, 89% within a minute.
const BAND_TOLERANCE_SECONDS = 60;
const BAND_TOLERANCE_FRACTION = 0.1;
const SINGLE_DEPARTURE_HEADWAY = 0;

// First-stop departures `start + k·headway` up to `end`, plus `end` itself.
export interface Band {
  start: number; // seconds from midnight of the service day; GTFS allows past 86400
  end: number;
  headway: number;
}

export function bandDepartures({ start, end, headway }: Band): number {
  return headway === SINGLE_DEPARTURE_HEADWAY
    ? 1
    : Math.ceil((end - start) / headway) + 1;
}

export interface ScheduleLane {
  patternIndex: number;
  serviceIndex: number;
  bands: Band[];
}

// A lane before its service has an index.
interface KeyedLane extends ServiceLane {
  patternIndex: number;
  bands: Band[];
}

// `offsets`: seconds from the first stop's departure to each stop.
export interface SchedulePattern {
  laneId: number;
  offsets: readonly number[];
}

export interface Timetable {
  patterns: SchedulePattern[];
  lanes: ScheduleLane[];
  services: Service[];
  exceptions: Exception[];
}

// GTFS frequencies run strictly before `end_time`, so the band end is pulled back to a departure.
function frequencyBands(
  feeds: readonly { feedId: string; feed: GtfsFeed }[],
): Map<string, Band[]> {
  const bands = new Map<string, Band[]>();
  for (const { feedId, feed } of feeds) {
    for (const row of feed.frequencies) {
      const start = toSeconds(row.start_time ?? "");
      const until = toSeconds(row.end_time ?? "");
      const headway = Number(row.headway_secs);
      if (
        start === null ||
        until === null ||
        !Number.isFinite(headway) ||
        headway <= 0 ||
        until < start
      ) {
        continue;
      }
      const trips = Math.max(0, Math.ceil((until - start) / headway) - 1);
      const key = `${feedId}:${row.trip_id}`;
      const band = { start, end: start + trips * headway, headway };
      const existing = bands.get(key);
      if (existing) {
        existing.push(band);
      } else {
        bands.set(key, [band]);
      }
    }
  }
  return bands;
}

// Headway is the band's mean, so its last modeled departure lands on the last real one.
export function deriveBands(departures: readonly number[]): Band[] {
  const sorted = [...new Set(departures)].sort((left, right) => left - right);
  const bands: Band[] = [];
  let first = 0;
  while (first < sorted.length) {
    if (first + 1 >= sorted.length) {
      bands.push({
        start: sorted[first],
        end: sorted[first],
        headway: SINGLE_DEPARTURE_HEADWAY,
      });
      first += 1;
      continue;
    }
    let last = first + 1;
    while (last + 1 < sorted.length) {
      const mean = (sorted[last] - sorted[first]) / (last - first);
      const gap = sorted[last + 1] - sorted[last];
      const tolerance = Math.max(
        BAND_TOLERANCE_SECONDS,
        mean * BAND_TOLERANCE_FRACTION,
      );
      if (Math.abs(gap - mean) > tolerance) {
        break;
      }
      last += 1;
    }
    bands.push({
      start: sorted[first],
      end: sorted[last],
      headway: Math.round((sorted[last] - sorted[first]) / (last - first)),
    });
    first = last + 1;
  }
  return bands;
}

// Patterns come from `committed`, which the graph indexes; no share rule, since a dropped pattern is still boardable. Sorted for stable bytes.
export function buildTimetable(
  loaded: readonly LoadedFeed[],
  committed: TransitTopology,
  history?: PublishedHistory<KeyedLane>, // omitted, nothing is carried forward
): Timetable {
  const { topology } = buildTopology(
    loaded,
    0,
    undefined,
    undefined,
    undefined,
    committed,
  );
  const feeds = loaded.map(({ source, feed }) => ({ feedId: source.id, feed }));
  const frequencies = frequencyBands(feeds);

  const patterns: SchedulePattern[] = committed.patterns.map((pattern) => ({
    laneId: pattern.laneId,
    offsets: pattern.offsets,
  }));
  const running = new Map(
    topology.patterns.map((pattern) => [pattern.laneId, pattern]),
  );

  const usedServices = new Set<string>();
  const draft: KeyedLane[] = [];
  committed.patterns.forEach((committedPattern, patternIndex) => {
    const pattern = running.get(committedPattern.laneId);
    if (!pattern) {
      return;
    }
    const departuresOf = new Map<string, number[]>();
    const bandsOf = new Map<string, Band[]>();
    for (const trip of pattern.trips) {
      usedServices.add(trip.serviceKey);
      const published = frequencies.get(`${trip.feedId}:${trip.tripId}`);
      if (published) {
        // A frequency trip's stop_times are only a template.
        const existing = bandsOf.get(trip.serviceKey);
        if (existing) {
          existing.push(...published);
        } else {
          bandsOf.set(trip.serviceKey, [...published]);
        }
      } else {
        const existing = departuresOf.get(trip.serviceKey);
        if (existing) {
          existing.push(trip.departure);
        } else {
          departuresOf.set(trip.serviceKey, [trip.departure]);
        }
      }
    }

    for (const serviceKey of [
      ...new Set([...bandsOf.keys(), ...departuresOf.keys()]),
    ].sort()) {
      draft.push({
        patternIndex,
        serviceKey,
        bands: [
          ...(bandsOf.get(serviceKey) ?? []),
          ...deriveBands(departuresOf.get(serviceKey) ?? []),
        ].sort(
          (left, right) =>
            left.start - right.start ||
            left.end - right.end ||
            left.headway - right.headway,
        ),
      });
    }
  });

  const published = {
    lanes: draft,
    ...collectServices(feeds, usedServices),
  };
  const timetable = history
    ? carryForward(
        published,
        history,
        ({ patternIndex }) =>
          committed.routes[committed.patterns[patternIndex].routeIndex].id,
      )
    : published;
  const { services } = timetable;
  const exceptions = closeEndedServices(services, timetable.exceptions);
  const indexOfService = new Map(
    services.map((service, index) => [service.key, index]),
  );
  const lanes: ScheduleLane[] = timetable.lanes.map(
    ({ patternIndex, serviceKey, bands }) => ({
      patternIndex,
      serviceIndex: indexOfService.get(serviceKey) ?? 0,
      bands,
    }),
  );
  lanes.sort(
    (left, right) =>
      left.patternIndex - right.patternIndex ||
      left.serviceIndex - right.serviceIndex,
  );

  const ridden = new Set(lanes.map(({ patternIndex }) => patternIndex));
  committed.patterns.forEach(({ laneId, routeIndex, stops }, patternIndex) => {
    if (!ridden.has(patternIndex)) {
      const [from, to] = [stops[0], stops[stops.length - 1]].map(
        (stop) => committed.stations[stop]?.name ?? "?",
      );
      console.error(
        `transit-schedule: WARNING lane ${laneId} ` +
          `(${committed.routes[routeIndex]?.shortName ?? "?"}: ${from} to ${to}) has no trips in ` +
          "the feed; rebuilding data/transit drops it.",
      );
    }
  });

  return { patterns, lanes, services, exceptions };
}

// A published record, its lanes matched to `committed` by id and its services keyed by feed.
export function decodeTimetable(
  bytes: Uint8Array,
  cityId: string,
  committed: TransitTopology,
): LaneSchedule<KeyedLane> {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const serviceCount = view.getUint32(16, true);
  const exceptionCount = view.getUint32(20, true);
  const patternCount = view.getUint32(24, true);
  const laneCount = view.getUint32(28, true);
  const serviceOffset = view.getUint16(6, true);
  const exceptionOffset = serviceOffset + serviceCount * SERVICE_BYTES;
  const patternOffset = exceptionOffset + exceptionCount * EXCEPTION_BYTES;
  const laneOffset = patternOffset + patternCount * PATTERN_BYTES;
  const bandOffset = laneOffset + laneCount * LANE_BYTES;

  const patternOf = new Map(
    committed.patterns.map(({ laneId }, index) => [laneId, index]),
  );
  const keys = Array.from({ length: serviceCount }, (_, index) => `:${index}`);
  const lanes: KeyedLane[] = [];
  for (let index = 0; index < laneCount; index++) {
    const record = laneOffset + index * LANE_BYTES;
    const laneId = view.getUint32(
      patternOffset + view.getUint16(record, true) * PATTERN_BYTES,
      true,
    );
    const patternIndex = patternOf.get(laneId);
    if (patternIndex === undefined) {
      continue; // The deployed graph can't board it.
    }
    const routeId =
      committed.routes[committed.patterns[patternIndex].routeIndex].id;
    const feed = feedsOf(cityId).find(({ routePrefix }) =>
      routeId.startsWith(routePrefix),
    );
    const service = view.getUint16(record + 2, true);
    keys[service] = `${feed?.id ?? ""}:${service}`;
    const cursor: Cursor = {
      offset: bandOffset + view.getUint32(record + 8, true),
    };
    const bands: Band[] = [];
    let start = 0;
    for (let left = view.getUint16(record + 4, true); left > 0; left--) {
      start += readUnsignedVarint(bytes, cursor);
      const end = start + readUnsignedVarint(bytes, cursor);
      bands.push({ start, end, headway: readUnsignedVarint(bytes, cursor) });
    }
    lanes.push({ patternIndex, serviceKey: keys[service], bands });
  }
  return {
    lanes,
    services: decodeServices(view, serviceOffset, keys),
    exceptions: decodeExceptions(view, exceptionOffset, exceptionCount, keys),
  };
}

function push(bytes: number[], value: number): void {
  const scratch = new Uint8Array(10);
  const end = writeVarint(scratch, 0, value);
  for (let byte = 0; byte < end; byte++) {
    bytes.push(scratch[byte]);
  }
}

// Sections are padded to 4 bytes so records concatenated into the history file stay aligned.
export function encodeTimetable(
  timetable: Timetable,
  firstDay: number,
  lastDay: number,
): Uint8Array {
  const { patterns, lanes, services, exceptions } = timetable;
  const serviceIndex = new Map(
    services.map((service, index) => [service.key, index]),
  );

  const offsetBytes: number[] = [];
  const patternOffsets: number[] = [];
  for (const pattern of patterns) {
    patternOffsets.push(offsetBytes.length);
    let previous = 0;
    for (const offset of pattern.offsets) {
      push(offsetBytes, offset - previous);
      previous = offset;
    }
  }
  while (offsetBytes.length % 4 !== 0) {
    offsetBytes.push(0);
  }
  const offsetBlob = Uint8Array.from(offsetBytes);

  const serviceTable = encodeServices(services);
  const exceptionTable = encodeExceptions(exceptions, serviceIndex);

  const patternTable = new Uint8Array(patterns.length * PATTERN_BYTES);
  const patternView = new DataView(patternTable.buffer);
  patterns.forEach((pattern, index) => {
    const record = index * PATTERN_BYTES;
    patternView.setUint32(record, pattern.laneId, true);
    patternView.setUint16(record + 4, pattern.offsets.length, true);
    patternView.setUint32(record + 8, patternOffsets[index], true);
  });

  const bandBytes: number[] = [];
  const laneOffsets: number[] = [];
  for (const lane of lanes) {
    laneOffsets.push(bandBytes.length);
    let previous = 0;
    for (const band of lane.bands) {
      push(bandBytes, band.start - previous);
      push(bandBytes, band.end - band.start);
      push(bandBytes, band.headway);
      previous = band.start;
    }
  }
  while (bandBytes.length % 4 !== 0) {
    bandBytes.push(0);
  }
  const bandBlob = Uint8Array.from(bandBytes);

  const laneTable = new Uint8Array(lanes.length * LANE_BYTES);
  const laneView = new DataView(laneTable.buffer);
  lanes.forEach((lane, index) => {
    const record = index * LANE_BYTES;
    laneView.setUint16(record, lane.patternIndex, true);
    laneView.setUint16(record + 2, lane.serviceIndex, true);
    laneView.setUint16(record + 4, lane.bands.length, true);
    laneView.setUint32(record + 8, laneOffsets[index], true);
  });

  const serviceOffset = HEADER_BYTES;
  const exceptionOffset = serviceOffset + serviceTable.length;
  const patternOffset = exceptionOffset + exceptionTable.length;
  const laneOffset = patternOffset + patternTable.length;
  const bandOffset = laneOffset + laneTable.length;
  const blobOffset = bandOffset + bandBlob.length;
  const total = blobOffset + offsetBlob.length;

  const bytes = new Uint8Array(total);
  const view = new DataView(bytes.buffer);
  for (let index = 0; index < 4; index++) {
    bytes[index] = SCHEDULE_MAGIC.charCodeAt(index);
  }
  view.setUint16(4, SCHEDULE_FORMAT, true);
  view.setUint16(6, HEADER_BYTES, true);
  view.setUint32(8, firstDay, true);
  view.setUint32(12, lastDay, true);
  view.setUint32(16, services.length, true);
  view.setUint32(20, exceptions.length, true);
  view.setUint32(24, patterns.length, true);
  view.setUint32(28, lanes.length, true);
  view.setUint32(32, bandBlob.length, true);
  view.setUint32(36, offsetBlob.length, true);
  view.setUint32(RECORD_BYTES_OFFSET, total, true);
  bytes.set(serviceTable, serviceOffset);
  bytes.set(exceptionTable, exceptionOffset);
  bytes.set(patternTable, patternOffset);
  bytes.set(laneTable, laneOffset);
  bytes.set(bandBlob, bandOffset);
  bytes.set(offsetBlob, blobOffset);
  return bytes;
}

// Every published record, its lanes matched to `committed`, newest first.
async function publishedRecords(
  cityId: string,
  committed: TransitTopology,
): Promise<DatedSchedule<KeyedLane>[]> {
  const records = await readRecords(SCHEDULE_DIR, cityId, (view) =>
    view.getUint32(RECORD_BYTES_OFFSET, true),
  );
  return records.map((record) => ({
    firstDay: firstDayOf(record),
    schedule: decodeTimetable(record, cityId, committed),
  }));
}

function keyedSchedule(timetable: Timetable): LaneSchedule<KeyedLane> {
  const { services, exceptions } = timetable;
  return {
    lanes: timetable.lanes.map(({ patternIndex, serviceIndex, bands }) => ({
      patternIndex,
      serviceKey: services[serviceIndex].key,
      bands,
    })),
    services,
    exceptions,
  };
}

// The committed lanes a train still runs on, by the feeds or by the timetable they have yet to replace.
export async function runningLanes(
  cityId: string,
  loaded: readonly LoadedFeed[],
  committed: TransitTopology,
): Promise<Set<number>> {
  const today = dayNumber(localDay(new Date()));
  const records = await publishedRecords(cityId, committed);
  const timetable = buildTimetable(loaded, committed, {
    records: records.map(({ schedule }) => schedule),
    today,
  });
  return new Set(
    lanesFrom(keyedSchedule(timetable), today).map(
      ({ patternIndex }) => committed.patterns[patternIndex].laneId,
    ),
  );
}

export interface ScheduleUpdate {
  // Lines that have lost most of last week's departures, each in one direction.
  stopped: string[];
  changed: boolean;
  firstDay: number;
  patterns: number;
  lanes: number;
  bands: number;
  services: number;
  bytes: number;
  sha256: string;
}

export async function updateTransitSchedule(
  cityId: string,
  today: string,
): Promise<ScheduleUpdate> {
  await mkdir(SCHEDULE_DIR, { recursive: true });
  // Not rebuilt from today's feeds: the deployed graph boards the committed lane ids and offsets.
  const topologyPath = join(TRANSIT_DIR, `${cityId}.bin`);
  const committed = decodeTopology(
    new Uint8Array(await readFile(topologyPath)),
  );
  const day = dayNumber(today);
  const records = await publishedRecords(cityId, committed);
  const timetable = buildTimetable(await loadFeeds(cityId), committed, {
    records: records.map(({ schedule }) => schedule),
    today: day,
  });
  const stopped = stoppedLines(
    keyedSchedule(timetable),
    records,
    day,
    ({ patternIndex }) => {
      const { routeIndex, direction } = committed.patterns[patternIndex];
      return `${committed.routes[routeIndex].id} (direction ${direction})`;
    },
    ({ bands }) => bands.reduce((sum, band) => sum + bandDepartures(band), 0),
  );
  const { changed, firstDay, record } = await publishRecord({
    directory: SCHEDULE_DIR,
    cityId,
    candidate: encodeTimetable(timetable, day, CURRENT_LAST_DAY),
    headerBytes: HEADER_BYTES,
    today: day,
    label: "transit-schedule",
  });

  const bands = timetable.lanes.reduce(
    (sum, lane) => sum + lane.bands.length,
    0,
  );
  console.error(
    `transit-schedule: ${cityId} ${timetable.patterns.length} patterns, ` +
      `${timetable.lanes.length} lanes, ${bands} bands, ` +
      `${timetable.services.length} services, in effect from ${dayString(firstDay)} ` +
      `(${changed ? "changed" : "unchanged"}, ${record.length} bytes)`,
  );

  return {
    stopped,
    changed,
    firstDay,
    patterns: timetable.patterns.length,
    lanes: timetable.lanes.length,
    bands,
    services: timetable.services.length,
    bytes: record.length,
    sha256: createHash("sha256").update(record).digest("hex"),
  };
}

// One `today` for the run, so cities open new records on the same day even across midnight.
if (import.meta.main) {
  // Declared so parseArgs accepts them; scripts/cache.ts reads argv itself.
  const { values } = parseArgs({
    options: {
      city: { type: "string" },
      offline: { type: "boolean" },
      refresh: { type: "boolean" },
    },
  });
  const cities = values.city === undefined ? TRANSIT_CITIES : [values.city];
  const today = localDay(new Date());
  const stopped: string[] = [];
  for (const cityId of cities) {
    const update = await updateTransitSchedule(cityId, today);
    stopped.push(...update.stopped.map((line) => `${cityId} ${line}`));
  }
  if (stopped.length > 0) {
    // Fails the step once everything is written; the daily job publishes all the same.
    console.log(
      `::error title=Lines with few or no trains::${stopped.join(", ")}: under a quarter of last week's departures. Unless the service really stopped, rebuild data/transit and deploy.`,
    );
    process.exitCode = 1;
  }
}
