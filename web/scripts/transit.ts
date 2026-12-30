// Not clipped to land: cutting BART at the shoreline would sever the tube mid-bay.

import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { parseArgs } from "node:util";
import { decodeSubway } from "../src/subway/format";
import { type Cursor, readUnsignedVarint } from "../src/tiles/varint";
import { toSeconds } from "./ferries";
import {
  COORD_SCALE,
  EARTH_RADIUS_METERS,
  haversineMeters,
  UNNAMED_ID,
  writeVarint,
} from "./geometry";
import {
  fetchGtfsZipFile,
  type GtfsFeed,
  type GtfsRow,
  parseGtfs,
} from "./gtfs";
import { fetchStationEntrances, type OsmStationEntrance } from "./overpass";
import { DATA_DIR } from "./paths";
import { type Coord, NY_STATE_OPEN_DATA } from "./socrata";
import {
  buildComplexes,
  type ComplexGroup,
  type ComplexModel,
  centroid,
  clusterByName,
  parseColor,
  publishedTransfers,
  type Rgb,
  stationNamesAgree,
  stationNameTokens,
} from "./subway-format";

export const TRANSIT_DIR = join(DATA_DIR, "transit");
const SUBWAY_DIR = join(DATA_DIR, "subway");

export const TRANSIT_MAGIC = "TRNS";
export const TRANSIT_FORMAT = 2;
const HEADER_BYTES = 64;
const STATION_BYTES = 16;
const ENTRANCE_BYTES = 16;
const ROUTE_BYTES = 12;
const PATTERN_BYTES = 16;
const SURFACE_FLAG = 1;
const SPLIT_FLAG = 2;
const ENTRY_FLAG = 1;
const EXIT_FLAG = 2;
// The transfer section, after the name table: a v2 reader never looks past the names.
const COMPLEX_BYTES = 8;
const TRANSFER_BYTES = 8;
const PUBLISHED_FLAG = 1;

// A `sides` mask: bit d for GTFS `direction_id` d.
export const NORTHBOUND_SIDE = 1;
export const SOUTHBOUND_SIDE = 2;
export const BOTH_SIDES = 3;

// Indexed by the `kind` byte; "passage" covers every corridor, where the walk is the cost.
export const ENTRANCE_KINDS = [
  "stair",
  "escalator",
  "elevator",
  "ramp",
  "station house",
  "passage",
] as const;
export type EntranceKind = (typeof ENTRANCE_KINDS)[number];

// NUL: a GTFS route id or stop name may carry any printable character.
const KEY_SEPARATOR = "\u0000";

const DEFAULT_ROUTE_COLOR = "FFFFFF";
const DEFAULT_TEXT_COLOR = "000000";

// Min share of its (route, direction)'s trips a pattern needs; the busiest is always kept.
const MIN_PATTERN_SHARE = 0.02;

// How far a renamed stop may also move, across its intersection at most (61 m, Muni in 2026).
const SAME_STOP_METERS = 75;

export interface TransitFeedSource {
  id: string; // namespaces stop and service ids across feeds
  name: string;
  url: string;
  cacheKey: string;
  archive?: string; // the feed's own zip inside the downloaded one
  routeTypes: ReadonlySet<string>;
  // Kept route_short_names, where the route type alone also admits other routes.
  routeNames?: ReadonlySet<string>;
  // Matches the display ingest's prefix, so TRNS and SBWY ids agree.
  routePrefix: string;
  // BART splits each line into "-N"/"-S" route_ids; a non-route_id key becomes the short name.
  groupKey: (row: GtfsRow) => string;
  // Muni publishes nothing that separates its subway platforms from curbside stops.
  underground: ReadonlySet<string>;
  // Only some stations have a parent row, so the rest are merged and surfaced as if none did.
  someParents?: boolean;
  // Rows of stops.txt no rider can board at, by name: their calls are dropped.
  unboardable?: ReadonlySet<string>;
  displayName?: (feedName: string) => string;
  entrances?: (feed: GtfsFeed) => Promise<FeedEntrances>;
  // Complexes an agency publishes beyond its transfers.txt pairs.
  complexGroups?: () => Promise<ComplexGroup[]>;
}

export interface FeedEntrance extends Coord {
  stationId: string; // the feed's parent stop id
  kind: EntranceKind;
  entry: boolean;
  exit: boolean;
  // `null` defers to the right-hand rule.
  sides: number | null;
}

export interface FeedEntrances {
  entrances: readonly FeedEntrance[];
  // No free crossover, so the graph gives each direction its own node.
  split: ReadonlySet<string>;
}

const NO_UNDERGROUND: ReadonlySet<string> = new Set<string>();

// Exactly as the feed names them; Forest Hill's outbound platform lacks the "Metro" prefix.
const MUNI_UNDERGROUND: ReadonlySet<string> = new Set([
  "Chinatown - Rose Pak Station",
  "Forest Hill Station Outbound",
  "Metro Castro Station/Downtown",
  "Metro Castro Station/Outbound",
  "Metro Church Station/Downtown",
  "Metro Church Station/Outbound",
  "Metro Civic Center Station/Downtn",
  "Metro Civic Center Station/Outbd",
  "Metro Embarcadero Station",
  "Metro Forest Hill Station/Downtown",
  "Metro Montgomery Station/Downtown",
  "Metro Montgomery Station/Outbound",
  "Metro Powell Station/Downtown",
  "Metro Powell Station/Outbound",
  "Metro Van Ness Station",
  "Union Square/Market St Station Northbound",
  "Union Square/Market St Station Southbound",
  "Van Ness Station Outbound",
  "West Portal Station",
  "Yerba Buena/Moscone Station Northbound",
  "Yerba Buena/Moscone Station Southbound",
]);

const MUNI_PLATFORM_WORDS: ReadonlySet<string> = new Set([
  "downtown",
  "downtn",
  "inbound",
  "outbound",
  "outbd",
  "northbound",
  "southbound",
]);

const METRO_PREFIX = "Metro ";
const STATION_SUFFIX = " Station";

// "Metro Castro Station/Downtown" -> "Castro". Display only; matching keys on the feed's name.
export function muniStationName(feedName: string): string {
  let display = feedName.trim();
  if (display.startsWith(METRO_PREFIX)) {
    display = display.slice(METRO_PREFIX.length);
  }
  const lastBreak = Math.max(
    display.lastIndexOf("/"),
    display.lastIndexOf(" "),
  );
  const tail = display.slice(lastBreak + 1).toLowerCase();
  if (lastBreak > 0 && MUNI_PLATFORM_WORDS.has(tail)) {
    display = display.slice(0, lastBreak);
  }
  if (display.endsWith(STATION_SUFFIX)) {
    display = display.slice(0, -STATION_SUFFIX.length);
  }
  return display.trim();
}

// Anything with a stair in it is a stair: it costs the same descent as the escalator beside it.
const MTA_ENTRANCE_KINDS: Readonly<Record<string, EntranceKind>> = {
  Stair: "stair",
  "Stair/Escalator": "stair",
  "Stair/Ramp": "stair",
  "Stair/Ramp/Walkway": "stair",
  Escalator: "escalator",
  Elevator: "elevator",
  Ramp: "ramp",
  "Station House": "station house",
  "Easement - Street": "passage",
  "Easement - Passage": "passage",
  Walkway: "passage",
  Underpass: "passage",
  Overpass: "passage",
};

// "Subway Entrances and Exits: 2024"; it says nothing about which platform an entrance reaches.
const MTA_ENTRANCE_DATASET = "i9wp-a4ja";
const MTA_ENTRANCE_ROWS = 2_120;

// "MTA Subway Stations and Complexes": names each complex and lists its stations' GTFS ids.
const MTA_COMPLEX_DATASET = "5f5g-n3cz";
const MTA_COMPLEX_ROWS = 445;

interface MtaComplexRow {
  stop_name?: string;
  gtfs_stop_ids?: string;
}

// South Ferry and Whitehall St share a complex id but no transfers.txt pair.
async function mtaComplexGroups(): Promise<ComplexGroup[]> {
  const rows = await NY_STATE_OPEN_DATA.dataset<MtaComplexRow>(
    MTA_COMPLEX_DATASET,
    { $select: "stop_name,gtfs_stop_ids" },
    MTA_COMPLEX_ROWS,
  );
  return rows.map((row) => ({
    keys: (row.gtfs_stop_ids ?? "")
      .split(";")
      .map((id) => id.trim())
      .filter((id) => id !== "")
      .map((id) => `mta:${id}`),
    name: row.stop_name?.trim() || undefined,
  }));
}

interface MtaEntranceRow {
  gtfs_stop_id?: string;
  entrance_type?: string;
  entry_allowed?: string;
  exit_allowed?: string;
  entrance_latitude?: string;
  entrance_longitude?: string;
}

// One entry per line, `#` comments.
export function curatedLines(name: string): string[] {
  const text = readFileSync(join(TRANSIT_DIR, name), "utf-8");
  return text
    .split("\n")
    .map((line) => line.split("#")[0].trim())
    .filter((line) => line !== "");
}

// Six decimals (~0.1 m) is finer than the dataset's precision, so entrances never collide.
function entranceKey(stationId: string, lng: number, lat: number): string {
  return `${stationId} ${lng.toFixed(6)} ${lat.toFixed(6)}`;
}

export function parseSideOverrides(name: string): Map<string, number> {
  const overrides = new Map<string, number>();
  for (const line of curatedLines(name)) {
    const [stationId, lng, lat, side] = line.split(/\s+/);
    const mask =
      side === "N"
        ? NORTHBOUND_SIDE
        : side === "S"
          ? SOUTHBOUND_SIDE
          : side === "both"
            ? BOTH_SIDES
            : 0;
    if (mask === 0) {
      throw new Error(`${name}: "${line}" names no side (N, S or both)`);
    }
    overrides.set(entranceKey(stationId, Number(lng), Number(lat)), mask);
  }
  return overrides;
}

async function mtaEntrances(): Promise<FeedEntrances> {
  const rows = await NY_STATE_OPEN_DATA.dataset<MtaEntranceRow>(
    MTA_ENTRANCE_DATASET,
    { $select: "*" },
    MTA_ENTRANCE_ROWS,
  );
  const overrides = parseSideOverrides("nyc-entrance-sides.txt");
  // A moved stair would silently drop its override, so every override must match.
  const matched = new Set<string>();
  const entrances: FeedEntrance[] = [];
  for (const row of rows) {
    // A row naming two stations of one complex is a door into each.
    const stationIds = (row.gtfs_stop_id ?? "")
      .split(";")
      .map((id) => id.trim())
      .filter((id) => id !== "");
    const lat = Number(row.entrance_latitude);
    const lng = Number(row.entrance_longitude);
    const kind = MTA_ENTRANCE_KINDS[(row.entrance_type ?? "").trim()];
    if (
      stationIds.length === 0 ||
      !Number.isFinite(lat) ||
      !Number.isFinite(lng)
    ) {
      continue;
    } else if (kind === undefined) {
      console.error(`  entrance type "${row.entrance_type}": unknown, dropped`);
      continue;
    }
    const key = entranceKey(stationIds[0], lng, lat);
    const sides = overrides.get(key);
    if (sides !== undefined) {
      matched.add(key);
    }
    for (const stationId of stationIds) {
      entrances.push({
        stationId,
        lat,
        lng,
        kind,
        entry: row.entry_allowed === "YES",
        exit: row.exit_allowed === "YES",
        sides: sides ?? null,
      });
    }
  }
  if (matched.size !== overrides.size) {
    const lost = [...overrides.keys()].filter((key) => !matched.has(key));
    throw new Error(
      `nyc-entrance-sides.txt: ${lost.length} of ${overrides.size} overrides match no published` +
        ` entrance (${lost.join("; ")}). Re-read the dataset's own coordinates for them.`,
    );
  }
  return { entrances, split: new Set(curatedLines("nyc-no-crossover.txt")) };
}

// `location_type=2` stops; every BART mezzanine spans both platforms, so no station is split.
async function bartEntrances(feed: GtfsFeed): Promise<FeedEntrances> {
  const entrances: FeedEntrance[] = [];
  for (const stop of feed.stops) {
    const stationId = (stop.parent_station ?? "").trim();
    const lat = Number(stop.stop_lat);
    const lng = Number(stop.stop_lon);
    if (
      stop.location_type !== "2" ||
      stationId === "" ||
      !Number.isFinite(lat) ||
      !Number.isFinite(lng)
    ) {
      continue;
    }
    const name = (stop.stop_name ?? "").toLowerCase();
    entrances.push({
      stationId,
      lat,
      lng,
      kind: name.includes("elevator")
        ? "elevator"
        : name.includes("escalator")
          ? "escalator"
          : name.includes("ramp")
            ? "ramp"
            : "stair",
      entry: true,
      exit: true,
      sides: BOTH_SIDES,
    });
  }
  return { entrances, split: new Set<string>() };
}

// Muni's per-direction stops of one station sit at their own platform ends, up to a block apart.
const PLATFORM_ROW_METERS = 150;

// A Market Street concourse runs a block, so its far door is far from the feed's platform point.
const OSM_ENTRANCE_METERS = 150;

// Only catches a stale name: Montgomery's Sansome & Sutter door is 153 m from its platform.
const NAMED_ENTRANCE_METERS = 300;

const CLOSED_ACCESS: ReadonlySet<string> = new Set(["no", "private"]);

// Rounded out, since the query is cached by its text and a stop moving meters shouldn't refetch.
const ENTRANCE_BOX_MARGIN_DEGREES = 0.01;
const ENTRANCE_BOX_STEP = 100;

function outward(value: number, margin: number): number {
  const moved = value + margin;
  return (
    (margin < 0
      ? Math.floor(moved * ENTRANCE_BOX_STEP)
      : Math.ceil(moved * ENTRANCE_BOX_STEP)) / ENTRANCE_BOX_STEP
  );
}

function entranceBox(points: readonly Coord[]): {
  south: number;
  west: number;
  north: number;
  east: number;
} {
  const lats = points.map(({ lat }) => lat);
  const lngs = points.map(({ lng }) => lng);
  return {
    south: outward(Math.min(...lats), -ENTRANCE_BOX_MARGIN_DEGREES),
    west: outward(Math.min(...lngs), -ENTRANCE_BOX_MARGIN_DEGREES),
    north: outward(Math.max(...lats), ENTRANCE_BOX_MARGIN_DEGREES),
    east: outward(Math.max(...lngs), ENTRANCE_BOX_MARGIN_DEGREES),
  };
}

// `keys` are the per-direction station-table ids sharing one mezzanine.
export interface UndergroundStation {
  keys: readonly string[];
  names: readonly string[];
  points: readonly Coord[];
}

// Merged as the station table merges them, then directions chained on distance.
function undergroundStations(
  feed: GtfsFeed,
  underground: ReadonlySet<string>,
): UndergroundStation[] {
  const platforms: (Coord & { key: string; name: string })[] = [];
  for (const stop of feed.stops) {
    const name = stop.stop_name?.trim() ?? "";
    const lat = Number(stop.stop_lat);
    const lng = Number(stop.stop_lon);
    if (underground.has(name) && Number.isFinite(lat) && Number.isFinite(lng)) {
      platforms.push({ key: stop.stop_id, name, lat, lng });
    }
  }
  const rows = clusterByName(platforms).map((cluster) => ({
    ...centroid(cluster),
    key: cluster.map(({ key }) => key).sort()[0],
    name: cluster[0].name,
  }));

  const stations: UndergroundStation[] = [];
  const taken = new Set<string>();
  for (const seed of rows) {
    if (taken.has(seed.key)) {
      continue;
    }
    taken.add(seed.key);
    const members = [seed];
    for (let member = 0; member < members.length; member++) {
      for (const other of rows) {
        if (
          !taken.has(other.key) &&
          haversineMeters(members[member], other) <= PLATFORM_ROW_METERS
        ) {
          taken.add(other.key);
          members.push(other);
        }
      }
    }
    stations.push({
      keys: members.map(({ key }) => key),
      names: members.map(({ name }) => name),
      points: members.map(({ lat, lng }) => ({ lat, lng })),
    });
  }
  return stations;
}

// OSM tags the descent only where it is not a stair, so a node that says nothing is one.
function osmEntranceKind(node: OsmStationEntrance): EntranceKind {
  if (node.elevator) {
    return "elevator";
  } else if (node.escalator) {
    return "escalator";
  } else if (node.ramp) {
    return "ramp";
  } else {
    return "stair";
  }
}

// OSM `station_name`, minus "station", is a substring of the feed's; `name` is the street corner.
function namesStation(written: string, stationName: string): boolean {
  const wanted = written.toLowerCase().replaceAll("station", "").trim();
  return wanted !== "" && stationName.toLowerCase().includes(wanted);
}

// The named station wins over the nearest; in SF the unmatched are BART doors, already in its feed.
export function matchStationEntrances(
  stations: readonly UndergroundStation[],
  nodes: readonly OsmStationEntrance[],
): {
  entrances: FeedEntrance[];
  unmatched: OsmStationEntrance[];
  closed: OsmStationEntrance[];
} {
  const entrances: FeedEntrance[] = [];
  const unmatched: OsmStationEntrance[] = [];
  const closed: OsmStationEntrance[] = [];
  for (const node of nodes) {
    if (CLOSED_ACCESS.has((node.access ?? "").toLowerCase())) {
      closed.push(node);
      continue;
    }
    const written = node.stationName;
    const reachable = stations
      .map((station) => ({
        station,
        meters: Math.min(
          ...station.points.map((point) => haversineMeters(point, node)),
        ),
      }))
      .filter(({ meters }) => meters <= NAMED_ENTRANCE_METERS)
      .sort((left, right) => left.meters - right.meters);
    const named =
      written === undefined
        ? undefined
        : reachable.find(({ station }) =>
            station.names.some((name) => namesStation(written, name)),
          );
    const matched =
      named ?? reachable.find(({ meters }) => meters <= OSM_ENTRANCE_METERS);
    if (matched === undefined) {
      unmatched.push(node);
      continue;
    }
    for (const key of matched.station.keys) {
      entrances.push({
        stationId: key,
        lat: node.lat,
        lng: node.lng,
        kind: osmEntranceKind(node),
        entry: true,
        exit: true,
        sides: BOTH_SIDES,
      });
    }
  }
  return { entrances, unmatched, closed };
}

// For agencies publishing no entrances; every mezzanine of theirs is taken to span both directions.
async function osmEntrances(
  stations: readonly UndergroundStation[],
): Promise<FeedEntrances> {
  const { south, west, north, east } = entranceBox(
    stations.flatMap(({ points }) => points),
  );
  const nodes = await fetchStationEntrances(south, west, north, east);
  const { entrances, unmatched, closed } = matchStationEntrances(
    stations,
    nodes,
  );
  for (const node of closed) {
    const written = node.name ?? node.stationName ?? "unnamed";
    console.error(
      `  OSM entrance "${written}" at ${node.lat.toFixed(6)},${node.lng.toFixed(6)}: ` +
        `access=${node.access}, skipped`,
    );
  }
  for (const node of unmatched) {
    const written = node.stationName ?? node.name ?? "unnamed";
    console.error(
      `  OSM entrance "${written}" at ${node.lat.toFixed(6)},${node.lng.toFixed(6)}: ` +
        `no station within ${OSM_ENTRANCE_METERS} m, dropped`,
    );
  }
  for (const station of stations) {
    const doors = entrances.filter(
      ({ stationId }) => stationId === station.keys[0],
    );
    console.error(
      `  ${station.names.join(" + ")}: ${doors.length} OSM entrance(s)`,
    );
  }
  console.error(
    `  ${nodes.length} OSM node(s) in ${south},${west},${north},${east}, ` +
      `${closed.length} closed, ${unmatched.length} no station's, ` +
      `${entrances.length} entrance row(s)`,
  );
  return { entrances, split: new Set<string>() };
}

const muniEntrances = (feed: GtfsFeed): Promise<FeedEntrances> =>
  osmEntrances(undergroundStations(feed, MUNI_UNDERGROUND));

const patcoEntrances = (feed: GtfsFeed): Promise<FeedEntrances> =>
  osmEntrances(undergroundStations(feed, PATCO_ENCLOSED));

// The feed's own doors where a station has any, and OpenStreetMap's for the rest.
// Doors their source puts in the roadway, checked against the city's 2025 aerial photographs; a door
// its source moves is no longer matched.
const SEPTA_MISPLACED: readonly { from: Coord; to: Coord | null }[] = [
  // The shopping concourse's, in Market St's westbound lanes: the sidewalk beside it.
  {
    from: { lat: 39.961823, lng: -75.25949 },
    to: { lat: 39.961897, lng: -75.259479 },
  },
  // 37th St's, in Spruce St: the stair is mapped again under its canopy, 15 m north.
  { from: { lat: 39.951006, lng: -75.196855 }, to: null },
];
const MISPLACED_MATCH_METERS = 2;

/** Move the doors their source puts in the roadway, and drop the one that is mapped twice. */
export function placedDoors(doors: readonly FeedEntrance[]): FeedEntrance[] {
  return doors.flatMap((door) => {
    const misplaced = SEPTA_MISPLACED.find(
      ({ from }) => haversineMeters(from, door) <= MISPLACED_MATCH_METERS,
    );
    if (misplaced === undefined) {
      return [door];
    } else {
      return misplaced.to === null ? [] : [{ ...door, ...misplaced.to }];
    }
  });
}

async function septaEntrances(feed: GtfsFeed): Promise<FeedEntrances> {
  const { entrances: published } = await bartEntrances(feed);
  const listed = new Set(published.map(({ stationId }) => stationId));
  const called = new Set(feed.stopTimes.map((time) => time.stop_id));
  // The parents stand among the rest, so a door of theirs isn't given to a neighbor.
  const stops = feed.stops.filter(
    (stop) =>
      listed.has(stop.stop_id) ||
      (called.has(stop.stop_id) && (stop.parent_station ?? "").trim() === ""),
  );
  const { entrances: mapped } = await osmEntrances(
    undergroundStations({ ...feed, stops }, SEPTA_ENCLOSED),
  );
  return {
    entrances: placedDoors([
      ...published,
      ...mapped.filter(({ stationId }) => !listed.has(stationId)),
    ]),
    split: new Set<string>(),
  };
}

// Stations entered by a stair, exactly as the feed names them: all of the L and the Broad Street
// lines, elevated or not, and the trolleys' tunnel. A trolley's street stop is boarded off the curb.
const SEPTA_ENCLOSED: ReadonlySet<string> = new Set([
  "13th St",
  "15th St/City Hall Station",
  "19th St",
  "22nd St",
  "2nd St",
  "33rd St",
  "34th St",
  "36th-Sansom",
  "37th-Spruce",
  "40th St",
  "46th St",
  "52nd St",
  "56th St",
  "5th St/Independence Hall",
  "60th St",
  "63rd St",
  "69th Street Transit Center",
  "8th-Market",
  "Arrott Transit Center",
  "Berks",
  "Broad-Allegheny",
  "Broad-Girard",
  "Broad-Spring Garden",
  "Cecil B. Moore",
  "Chinatown",
  "Church",
  "Drexel Station at 30th St",
  "Ellsworth-Federal",
  "Erie",
  "Erie-Torresdale",
  "Fairmount",
  "Fern Rock Transit Center",
  "Frankford Transit Center",
  "Front-Girard",
  "Hunting Park",
  "Huntingdon",
  "Kensington-Allegheny",
  "Logan",
  "Lombard-South",
  "Millbourne",
  "NRG Station",
  "North Philadelphia",
  "Olney Transit Center",
  "Oregon",
  "Race Vine Station - BSL",
  "Snyder",
  "Somerset",
  "Spring Garden",
  "Susquehanna-Dauphin",
  "Tasker-Morris",
  "Tioga",
  "Walnut-Locust",
  "Wyoming",
  "York-Dauphin",
]);

// Every PATCO stop, as its feed names them; those past Camden are out of the region.
const PATCO_ENCLOSED: ReadonlySet<string> = new Set([
  "12-13th and Locust",
  "15-16th and Locust",
  "8th and Market",
  "9-10th and Locust",
  "Ashland",
  "Broadway",
  "City Hall",
  "Collingswood",
  "Ferry Avenue",
  "Franklin Square",
  "Haddonfield",
  "Lindenwold",
  "Westmont",
  "Woodcrest",
]);

const SEPTA_UNBOARDABLE: ReadonlySet<string> = new Set([
  "96 Signal - not a stop",
  "Employee Platform - Employees Only",
]);

const SEPTA_NAMES: Readonly<Record<string, string>> = {
  "15th St/City Hall Station": "15th St/City Hall",
  "Race Vine Station - BSL": "Race-Vine",
};

/** A SEPTA stop's name for riders, without its far- or near-side note: "Spruce St & 40th St - FS". */
export function septaStationName(feedName: string): string {
  const name = feedName.trim();
  return SEPTA_NAMES[name] ?? name.replace(/ - (?:FS|MBFS|MBNS)$/, "");
}

// Joined below ground, though neither feed lists a transfer; the ids are the feeds' stop ids.
const PHL_CONCOURSES: readonly ComplexGroup[] = [
  { keys: ["septa:2455", "septa:283"], name: "13th St" },
  { keys: ["septa:21531", "patco:11"], name: "8th-Market" },
  { keys: ["septa:1282", "patco:14", "patco:13"], name: "Walnut-Locust" },
];

// Exactly as the feed names them; OpenStreetMap tags every platform of these in a tunnel.
const METROLINK_UNDERGROUND: ReadonlySet<string> = new Set([
  "8TH & PINE METROLINK STATION",
  "CONVENTION CENTER METROLINK STATION",
  "SKINKER METROLINK STATION",
  "UNIVERSITY CITY-BIG BEND METROLINK STATION",
]);

const METROLINK_SUFFIXES = [" METROLINK STATION", " STATION"];
const METROLINK_WORDS: Readonly<Record<string, string>> = {
  debaliviere: "DeBaliviere",
  jjk: "JJK",
  umsl: "UMSL",
};

// "8TH & PINE METROLINK STATION" -> "8th & Pine". Display only; matching keys on the feed's name.
export function metroLinkStationName(feedName: string): string {
  let display = feedName.trim();
  const suffix = METROLINK_SUFFIXES.find((ending) => display.endsWith(ending));
  if (suffix !== undefined) {
    display = display.slice(0, -suffix.length);
  }
  return display
    .toLowerCase()
    .replace(
      /[^\s-]+/g,
      (word) =>
        METROLINK_WORDS[word] ?? word.charAt(0).toUpperCase() + word.slice(1),
    );
}

// Whether a route row is one the source rides, by its type and, where given, its short name.
export function keepsRoute(source: TransitFeedSource, row: GtfsRow): boolean {
  return (
    source.routeTypes.has(row.route_type) &&
    (source.routeNames === undefined ||
      source.routeNames.has(row.route_short_name?.trim() ?? ""))
  );
}

// route_type 0 light rail, 1 subway, 2 rail (Staten Island Railway, MetroLink), 5 cable car.
const CITY_FEEDS: Readonly<Record<string, readonly TransitFeedSource[]>> = {
  nyc: [
    {
      id: "mta",
      name: "MTA subway",
      url: "https://rrgtfsfeeds.s3.amazonaws.com/gtfs_subway.zip",
      cacheKey: "gtfs-subway",
      routeTypes: new Set(["1", "2"]),
      routePrefix: "",
      groupKey: (row) => row.route_id,
      underground: NO_UNDERGROUND,
      entrances: mtaEntrances,
      complexGroups: mtaComplexGroups,
    },
  ],
  sf: [
    {
      id: "muni",
      name: "SFMTA Muni",
      url: "https://muni-gtfs.apps.sfmta.com/data/muni_gtfs-current.zip",
      cacheKey: "gtfs-muni",
      routeTypes: new Set(["0", "5"]),
      routePrefix: "muni:",
      groupKey: (row) => row.route_id,
      underground: MUNI_UNDERGROUND,
      displayName: muniStationName,
      entrances: muniEntrances,
    },
    {
      id: "bart",
      name: "BART",
      url: "https://www.bart.gov/dev/schedules/google_transit.zip",
      cacheKey: "gtfs-bart",
      routeTypes: new Set(["1"]),
      routePrefix: "bart:",
      groupKey: (row) => (row.route_short_name ?? "").split("-")[0].trim(),
      underground: NO_UNDERGROUND,
      entrances: bartEntrances,
    },
  ],
  // Route ids carry the service period ("19875B", "20008B"), so lines are matched by short name.
  stl: [
    {
      id: "metrolink",
      name: "MetroLink",
      url: "https://www.metrostlouis.org/Transit/google_transit.zip",
      cacheKey: "gtfs-metrolink",
      routeTypes: new Set(["2"]),
      routeNames: new Set(["MLB", "MLR"]),
      routePrefix: "metrolink:",
      groupKey: (row) => row.route_short_name?.trim() ?? "",
      underground: METROLINK_UNDERGROUND,
      displayName: metroLinkStationName,
    },
  ],
  phl: [
    {
      id: "septa",
      name: "SEPTA",
      url: "https://github.com/septadev/GTFS/releases/latest/download/gtfs_public.zip",
      cacheKey: "gtfs-septa",
      archive: "google_bus.zip",
      routeTypes: new Set(["0", "1"]),
      routeNames: new Set([
        "L1",
        "B1",
        "B2",
        "B3",
        "T1",
        "T2",
        "T3",
        "T4",
        "T5",
        "G1",
        "D1",
        "D2",
        "M1",
      ]),
      routePrefix: "septa:",
      groupKey: (row) => row.route_short_name?.trim() ?? "",
      underground: SEPTA_ENCLOSED,
      unboardable: SEPTA_UNBOARDABLE,
      someParents: true,
      displayName: septaStationName,
      entrances: septaEntrances,
      complexGroups: async () => [...PHL_CONCOURSES],
    },
    {
      id: "patco",
      name: "PATCO",
      url: "https://rapid.nationalrtap.org/GTFSFileManagement/UserUploadFiles/13562/PATCO_GTFS.zip",
      cacheKey: "gtfs-patco",
      routeTypes: new Set(["0", "1", "2"]),
      routePrefix: "patco:",
      groupKey: (row) => row.route_short_name?.trim() ?? "",
      underground: PATCO_ENCLOSED,
      entrances: patcoEntrances,
    },
  ],
};

export const TRANSIT_CITIES: readonly string[] = Object.keys(CITY_FEEDS);

export function feedsOf(cityId: string): readonly TransitFeedSource[] {
  const feeds = CITY_FEEDS[cityId];
  if (!feeds) {
    throw new Error(
      `no transit feeds for ${cityId}; known: ${TRANSIT_CITIES.join(", ")}`,
    );
  } else {
    return feeds;
  }
}

export interface LoadedFeed {
  source: TransitFeedSource;
  feed: GtfsFeed;
}

/** A feed without its calls at the named stops. */
export function withoutStops(
  feed: GtfsFeed,
  names: ReadonlySet<string>,
): GtfsFeed {
  const dropped = new Set(
    feed.stops
      .filter((stop) => names.has(stop.stop_name?.trim() ?? ""))
      .map((stop) => stop.stop_id),
  );
  return {
    ...feed,
    stops: feed.stops.filter((stop) => !dropped.has(stop.stop_id)),
    stopTimes: feed.stopTimes.filter((time) => !dropped.has(time.stop_id)),
  };
}

export async function loadFeeds(cityId: string): Promise<LoadedFeed[]> {
  const loaded: LoadedFeed[] = [];
  for (const source of feedsOf(cityId)) {
    console.error(`transit: reading ${source.name}`);
    const feed = parseGtfs(
      await fetchGtfsZipFile(source.cacheKey, source.url, source.archive),
      source.routeTypes,
    );
    loaded.push({
      source,
      feed:
        source.unboardable === undefined
          ? feed
          : withoutStops(feed, source.unboardable),
    });
  }
  return loaded;
}

export interface TransitStation extends Coord {
  name: string;
  // Complex id from 1, the same the SBWY file carries; 0 for none.
  complex: number;
  surface: boolean;
  // No free crossover, so the graph gives each direction its own nodes.
  split: boolean;
}

export interface TransitComplex {
  id: number;
  name: string;
}

// Station indices; `seconds` null where the agency publishes no time, so the graph estimates it.
export interface TransitTransfer {
  from: number;
  to: number;
  seconds: number | null;
}

export interface TransitEntrance extends Coord {
  station: number;
  sides: number;
  kind: EntranceKind;
  entry: boolean;
  exit: boolean;
}

export interface TransitRoute {
  id: string;
  shortName: string;
  longName: string;
  color: Rgb;
  textColor: Rgb;
}

export interface PatternTrip {
  feedId: string;
  tripId: string;
  serviceKey: string; // `${feedId}:${serviceId}`
  // Seconds after service-day midnight at the first stop; a frequencies.txt trip's is a template.
  departure: number;
}

export interface TransitPattern {
  laneId: number;
  routeIndex: number;
  direction: number;
  stops: readonly number[]; // indices into the station table
  offsets: readonly number[]; // median seconds from the first stop, non-decreasing, [0] = 0
  trips: readonly PatternTrip[];
}

export interface TransitTopology {
  stations: readonly TransitStation[];
  entrances: readonly TransitEntrance[];
  routes: readonly TransitRoute[];
  patterns: readonly TransitPattern[];
  // Only complexes of two or more stations.
  complexes: readonly TransitComplex[];
  transfers: readonly TransitTransfer[];
}

export interface PatternCounts {
  raw: number;
  kept: number;
  droppedTrips: number;
}

function median(values: readonly number[]): number {
  const sorted = [...values].sort((left, right) => left - right);
  const middle = Math.floor(sorted.length / 2);
  if (sorted.length % 2 === 1) {
    return sorted[middle];
  } else {
    return Math.round((sorted[middle - 1] + sorted[middle]) / 2);
  }
}

// FNV-1a over station names: the id a pattern gets when it is first seen, and keeps from then on.
export function laneIdOf(
  routeId: string,
  direction: number,
  stopNames: readonly string[],
): number {
  const key = [routeId, String(direction), ...stopNames].join(KEY_SEPARATOR);
  let hash = 0x811c9dc5;
  for (const byte of new TextEncoder().encode(key)) {
    hash = Math.imul(hash ^ byte, 0x01000193) >>> 0;
  }
  return hash;
}

// The lowest route_id in a group supplies its names and colors.
function feedRoutes(
  feed: GtfsFeed,
  source: TransitFeedSource,
): { route: TransitRoute; feedRouteIds: string[] }[] {
  const groups = new Map<string, GtfsRow[]>();
  for (const row of feed.routes) {
    if (!keepsRoute(source, row)) {
      continue;
    }
    const key = source.groupKey(row);
    const group = groups.get(key);
    if (group) {
      group.push(row);
    } else {
      groups.set(key, [row]);
    }
  }

  const routes: { route: TransitRoute; feedRouteIds: string[] }[] = [];
  for (const [key, group] of groups) {
    const ordered = [...group].sort((left, right) =>
      left.route_id < right.route_id ? -1 : 1,
    );
    const [primary] = ordered;
    routes.push({
      route: {
        id: `${source.routePrefix}${key}`,
        shortName:
          key === primary.route_id
            ? (primary.route_short_name?.trim() ?? "")
            : key,
        longName: primary.route_long_name?.trim() ?? "",
        color: parseColor(primary.route_color ?? "", DEFAULT_ROUTE_COLOR),
        textColor: parseColor(
          primary.route_text_color ?? "",
          DEFAULT_TEXT_COLOR,
        ),
      },
      feedRouteIds: ordered.map((row) => row.route_id),
    });
  }
  return routes;
}

interface RawStation extends Coord {
  key: string; // `${feedId}:${stationId}`
  name: string;
  complex: number;
  surface: boolean;
}

// A feed with no `parent_station` anywhere gets its same-named nearby stops merged into stations.
function feedStations(
  feed: GtfsFeed,
  source: TransitFeedSource,
  keptTrips: ReadonlySet<string>,
): { stations: RawStation[]; stationOfStop: Map<string, string> } {
  const stopRow = new Map(feed.stops.map((stop) => [stop.stop_id, stop]));
  const publishesParents =
    source.someParents !== true &&
    feed.stops.some((stop) => (stop.parent_station ?? "").trim() !== "");

  const stationOfStop = new Map<string, string>();
  const raw = new Map<string, RawStation>();
  const seen = new Set<string>();
  for (const time of feed.stopTimes) {
    if (!keptTrips.has(time.trip_id) || seen.has(time.stop_id)) {
      continue;
    }
    seen.add(time.stop_id);
    const stop = stopRow.get(time.stop_id);
    const stationId = stop?.parent_station?.trim() || time.stop_id;
    const row = stopRow.get(stationId);
    const lat = Number(row?.stop_lat);
    const lng = Number(row?.stop_lon);
    if (row === undefined || !Number.isFinite(lat) || !Number.isFinite(lng)) {
      console.error(`  station ${stationId}: no coordinate, dropped`);
      continue;
    }
    const name = row.stop_name?.trim() ?? "";
    stationOfStop.set(time.stop_id, `${source.id}:${stationId}`);
    raw.set(`${source.id}:${stationId}`, {
      key: `${source.id}:${stationId}`,
      lat,
      lng,
      name,
      complex: 0,
      // A feed that models parent stations is describing enclosed places, not the curb.
      surface: !publishesParents && !source.underground.has(name),
    });
  }

  if (publishesParents) {
    return { stations: [...raw.values()], stationOfStop };
  } else {
    return mergeByName([...raw.values()], stationOfStop);
  }
}

// Single-link, so a terminal's three curbs become one station.
function mergeByName(
  stations: readonly RawStation[],
  stationOfStop: Map<string, string>,
): { stations: RawStation[]; stationOfStop: Map<string, string> } {
  const merged: RawStation[] = [];
  const mergedKeyOf = new Map<string, string>();
  for (const cluster of clusterByName(stations)) {
    // Lowest, so the key doesn't depend on feed order.
    const key = cluster.map(({ key: member }) => member).sort()[0];
    for (const member of cluster) {
      mergedKeyOf.set(member.key, key);
    }
    merged.push({
      ...centroid(cluster),
      key,
      name: cluster[0].name,
      complex: 0,
      surface: cluster.every((one) => one.surface),
    });
  }

  const remapped = new Map<string, string>();
  for (const [stopId, stationKey] of stationOfStop) {
    remapped.set(stopId, mergedKeyOf.get(stationKey) ?? stationKey);
  }
  return { stations: merged, stationOfStop: remapped };
}

// A long concourse: Embarcadero's BART and Muni platforms are about this far apart.
const NAMED_TRANSFER_METERS = 150;
// Muni's lone direction pairs stand 5-54 m apart; Powell's 76 m pair joins through BART.
const DIRECTION_PAIR_METERS = 60;

interface NamedJoin {
  left: string;
  right: string;
  meters: number;
}

// Neither SF feed publishes transfers: joins across feeds by name, and a Metro station's directions.
function namedGroups(
  stations: readonly RawStation[],
  feedOfKey: ReadonlyMap<string, string>,
  directionPlatforms: ReadonlySet<string>,
): { groups: ComplexGroup[]; joined: NamedJoin[] } {
  const parent = stations.map((_station, index) => index);
  const find = (index: number): number => {
    let root = index;
    while (parent[root] !== root) {
      root = parent[root];
    }
    parent[index] = root;
    return root;
  };
  const tokens = stations.map((station) => stationNameTokens(station.name));
  const joined: NamedJoin[] = [];
  for (let index = 0; index < stations.length; index++) {
    for (let other = index + 1; other < stations.length; other++) {
      const left = stations[index];
      const right = stations[other];
      const sameFeed = feedOfKey.get(left.key) === feedOfKey.get(right.key);
      const reach = !sameFeed
        ? NAMED_TRANSFER_METERS
        : directionPlatforms.has(left.key) && directionPlatforms.has(right.key)
          ? DIRECTION_PAIR_METERS
          : 0;
      const meters = haversineMeters(left, right);
      if (
        reach === 0 ||
        meters > reach ||
        !stationNamesAgree(tokens[index], tokens[other])
      ) {
        continue;
      }
      joined.push({ left: left.name, right: right.name, meters });
      parent[find(index)] = find(other);
    }
  }

  const members = new Map<number, string[]>();
  for (let index = 0; index < stations.length; index++) {
    const root = find(index);
    const group = members.get(root);
    if (group) {
      group.push(stations[index].key);
    } else {
      members.set(root, [stations[index].key]);
    }
  }
  const groups = [...members.values()]
    .filter((keys) => keys.length > 1)
    .map((keys) => ({ keys }));
  return { groups, joined };
}

export interface FeedStationTable {
  source: TransitFeedSource;
  feed: GtfsFeed;
  stations: RawStation[];
  stationOfStop: Map<string, string>;
}

// A stop's station key: the merged station it rides from, else its parent, else itself.
function stationKeyOf(table: FeedStationTable, stopId: string): string {
  const merged = table.stationOfStop.get(stopId);
  if (merged !== undefined) {
    return merged;
  }
  const stop = table.feed.stops.find((row) => row.stop_id === stopId);
  return `${table.source.id}:${stop?.parent_station?.trim() || stopId}`;
}

// The one complex model both the display and the routing ingest write, so their ids agree.
function complexModel(
  tables: readonly FeedStationTable[],
  groups: readonly ComplexGroup[],
): ComplexModel {
  const feedOfKey = new Map<string, string>();
  const directionPlatforms = new Set<string>();
  const stations: RawStation[] = [];
  for (const table of tables) {
    for (const station of table.stations) {
      feedOfKey.set(station.key, table.source.id);
      stations.push(station);
      if (table.source.underground.has(station.name)) {
        directionPlatforms.add(station.key);
      }
    }
  }
  stations.sort(
    (left, right) =>
      left.lat - right.lat ||
      left.lng - right.lng ||
      (left.name < right.name ? -1 : 1),
  );
  const named = namedGroups(stations, feedOfKey, directionPlatforms);
  for (const { left, right, meters } of named.joined) {
    console.error(
      `  one complex: "${left}" and "${right}", ${meters.toFixed(0)} m apart`,
    );
  }
  const displayOf = new Map(
    tables.map(({ source }) => [source.id, source.displayName]),
  );
  const published = tables.map((table) =>
    publishedTransfers(table.feed, (stopId) => stationKeyOf(table, stopId)),
  );
  return buildComplexes(
    stations.map(({ key, lat, lng, name }) => {
      const display = displayOf.get(feedOfKey.get(key) ?? "");
      return {
        key,
        lat,
        lng,
        name: display === undefined ? name : display(name),
      };
    }),
    published.flatMap(({ pairs }) => pairs),
    [...groups, ...named.groups],
    published.flatMap(({ blocked }) => blocked),
  );
}

// Trips of the feed's kept route types, keyed by trip id.
function keptTripsOf(feed: GtfsFeed, source: TransitFeedSource): Set<string> {
  const routeIds = new Set(
    feedRoutes(feed, source).flatMap(({ feedRouteIds }) => feedRouteIds),
  );
  return new Set(
    feed.trips
      .filter((trip) => routeIds.has(trip.route_id))
      .map((trip) => trip.trip_id),
  );
}

export async function loadComplexGroups(
  loaded: readonly LoadedFeed[],
): Promise<ComplexGroup[]> {
  const groups: ComplexGroup[] = [];
  for (const { source } of loaded) {
    if (source.complexGroups !== undefined) {
      console.error(`transit: reading ${source.name} complexes`);
      groups.push(...(await source.complexGroups()));
    }
  }
  return groups;
}

// For the display ingest: a stop's complex id, by feed id and the stop or parent id it names.
export function cityComplexes(
  loaded: readonly LoadedFeed[],
  groups: readonly ComplexGroup[],
): { complexOf: (feedId: string, stopId: string) => number } {
  const tables = loaded.map(({ source, feed }) => ({
    source,
    feed,
    ...feedStations(feed, source, keptTripsOf(feed, source)),
  }));
  const model = complexModel(tables, groups);
  const tableOf = new Map(tables.map((table) => [table.source.id, table]));
  return {
    complexOf: (feedId, stopId) => {
      const table = tableOf.get(feedId);
      return table === undefined
        ? 0
        : (model.complexOf.get(stationKeyOf(table, stopId)) ?? 0);
    },
  };
}

function tripStopTimes(feed: GtfsFeed): Map<string, GtfsRow[]> {
  const byTrip = new Map<string, GtfsRow[]>();
  for (const row of feed.stopTimes) {
    const rows = byTrip.get(row.trip_id);
    if (rows) {
      rows.push(row);
    } else {
      byTrip.set(row.trip_id, [row]);
    }
  }
  for (const rows of byTrip.values()) {
    rows.sort(
      (left, right) => Number(left.stop_sequence) - Number(right.stop_sequence),
    );
  }
  return byTrip;
}

interface RawPattern {
  laneId: number;
  routeIndex: number;
  direction: number;
  stops: number[];
  samples: number[][]; // per stop, one cumulative-seconds sample per trip
  trips: PatternTrip[];
}

// How far the worst-placed stop of one pattern is from the other's, or null for different runs.
function stopDrift(
  left: readonly Coord[],
  right: readonly Coord[],
): number | null {
  if (left.length !== right.length) {
    return null;
  } else {
    const drift = Math.max(
      ...left.map((stop, index) => haversineMeters(stop, right[index])),
    );
    return drift <= SAME_STOP_METERS ? drift : null;
  }
}

// Gives each pattern the id `committed` has for the same run, so a renamed stop moves no lane id: the
// graphs already on people's phones board by it. By where the stops are, since TRNS has no stop ids.
function keepLaneIds(
  patterns: readonly RawPattern[],
  routes: readonly TransitRoute[],
  stations: readonly Coord[],
  committed: TransitTopology,
): void {
  const hashed = new Set(patterns.map(({ laneId }) => laneId));
  const known = new Set(committed.patterns.map(({ laneId }) => laneId));
  const matches: { pattern: RawPattern; laneId: number; drift: number }[] = [];
  for (const pattern of patterns) {
    if (known.has(pattern.laneId)) {
      continue;
    }
    const stops = pattern.stops.map((stop) => stations[stop]);
    for (const lane of committed.patterns) {
      const sameRoute =
        committed.routes[lane.routeIndex].id === routes[pattern.routeIndex].id;
      if (
        !sameRoute ||
        lane.direction !== pattern.direction ||
        hashed.has(lane.laneId)
      ) {
        continue;
      }
      const drift = stopDrift(
        stops,
        lane.stops.map((stop) => committed.stations[stop]),
      );
      if (drift !== null) {
        matches.push({ pattern, laneId: lane.laneId, drift });
      }
    }
  }
  matches.sort(
    (left, right) =>
      left.drift - right.drift ||
      right.pattern.trips.length - left.pattern.trips.length ||
      left.laneId - right.laneId,
  );
  const matched = new Set<RawPattern>();
  const taken = new Set<number>();
  for (const { pattern, laneId } of matches) {
    if (!matched.has(pattern) && !taken.has(laneId)) {
      matched.add(pattern);
      taken.add(laneId);
      pattern.laneId = laneId;
    }
  }
}

// Meters east and north.
export interface Bearing {
  east: number;
  north: number;
}

const DEGREES_TO_METERS = (Math.PI / 180) * EARTH_RADIUS_METERS;

function offsetMeters(from: Coord, to: Coord): Bearing {
  const middle = (((from.lat + to.lat) / 2) * Math.PI) / 180;
  return {
    east: (to.lng - from.lng) * Math.cos(middle) * DEGREES_TO_METERS,
    north: (to.lat - from.lat) * DEGREES_TO_METERS,
  };
}

function offsetPoint(from: Coord, offset: Bearing): Coord {
  const middle = (from.lat * Math.PI) / 180;
  return {
    lng: from.lng + offset.east / (Math.cos(middle) * DEGREES_TO_METERS),
    lat: from.lat + offset.north / DEGREES_TO_METERS,
  };
}

function normalize(vector: Bearing): Bearing | null {
  const length = Math.hypot(vector.east, vector.north);
  if (length === 0) {
    return null;
  } else {
    return { east: vector.east / length, north: vector.north / length };
  }
}

export interface TrackAxis {
  origin: Coord; // on the rails
  bearing: Bearing; // the way a direction-0 train runs
}

// Closer to the axis than this, an entrance is astride the tracks and reaches both platforms.
const AMBIGUOUS_METERS = 8;

// NYC runs right-handed, so a stair reaches the platform of the direction whose right it is on.
export function sideMask(axis: TrackAxis, entrance: Coord): number {
  const offset = offsetMeters(axis.origin, entrance);
  const across =
    axis.bearing.east * offset.north - axis.bearing.north * offset.east;
  if (Math.abs(across) < AMBIGUOUS_METERS) {
    return BOTH_SIDES;
  } else if (across < 0) {
    return NORTHBOUND_SIDE;
  } else {
    return SOUTHBOUND_SIDE;
  }
}

// Coarse (a chord between neighboring stops), so only used to orient drawn track or as a fallback.
function rideBearings(
  stations: readonly TransitStation[],
  patterns: readonly TransitPattern[],
): (Bearing | null)[] {
  const sums: Bearing[] = stations.map(() => ({ east: 0, north: 0 }));
  for (const pattern of patterns) {
    if (pattern.direction !== 0) {
      continue;
    }
    const last = pattern.stops.length - 1;
    pattern.stops.forEach((station, index) => {
      const step = normalize(
        offsetMeters(
          stations[pattern.stops[Math.max(0, index - 1)]],
          stations[pattern.stops[Math.min(last, index + 1)]],
        ),
      );
      if (step !== null) {
        sums[station].east += step.east;
        sums[station].north += step.north;
      }
    });
  }
  return sums.map(normalize);
}

// Keyed by short + long name: SBWY has no route id, and NYC has three `S` shuttles.
export type RouteTracks = ReadonlyMap<string, readonly (readonly Coord[])[]>;

export function routeKey(shortName: string, longName: string): string {
  return [shortName, longName].join(KEY_SEPARATOR);
}

export function readRouteTracks(cityId: string): RouteTracks {
  const path = join(SUBWAY_DIR, `${cityId}.bin`);
  if (!existsSync(path)) {
    console.error(`  ${path}: no drawn track; siding entrances by the ride`);
    return new Map();
  }
  const file = readFileSync(path);
  const subway = decodeSubway(
    file.buffer.slice(
      file.byteOffset,
      file.byteOffset + file.byteLength,
    ) as ArrayBuffer,
  );
  const tracks = new Map<string, Coord[][]>();
  for (const line of subway.lines) {
    const route = subway.routes[line.route];
    if (route === undefined) {
      continue;
    }
    const points: Coord[] = [];
    for (let vertex = 0; vertex < line.lngs.length; vertex++) {
      points.push({ lng: line.lngs[vertex], lat: line.lats[vertex] });
    }
    const key = routeKey(route.shortName, route.longName);
    const drawn = tracks.get(key);
    if (drawn) {
      drawn.push(points);
    } else {
      tracks.set(key, [points]);
    }
  }
  return tracks;
}

// Each side of the station; a single GTFS shape segment is mostly quantization noise.
const TANGENT_METERS = 25;
const MAX_TRACK_METERS = 150;

// Measured from the track, not the station point: the feed puts Nevins St over the sidewalk.
function trackAxis(
  station: Coord,
  lines: readonly (readonly Coord[])[],
  ride: Bearing,
): TrackAxis | null {
  let bestLine: readonly Coord[] | null = null;
  let bestVertex = 0;
  let bestOffset: Bearing = { east: 0, north: 0 };
  let bestDistance = Number.POSITIVE_INFINITY;
  for (const line of lines) {
    const local = line.map((point) => offsetMeters(station, point));
    for (let vertex = 0; vertex + 1 < local.length; vertex++) {
      const from = local[vertex];
      const to = local[vertex + 1];
      const runEast = to.east - from.east;
      const runNorth = to.north - from.north;
      const lengthSquared = runEast * runEast + runNorth * runNorth;
      const along =
        lengthSquared === 0
          ? 0
          : Math.min(
              1,
              Math.max(
                0,
                -(from.east * runEast + from.north * runNorth) / lengthSquared,
              ),
            );
      const offset = {
        east: from.east + along * runEast,
        north: from.north + along * runNorth,
      };
      const distance = Math.hypot(offset.east, offset.north);
      if (distance < bestDistance) {
        bestDistance = distance;
        bestLine = line;
        bestVertex = vertex;
        bestOffset = offset;
      }
    }
  }
  if (bestLine === null || bestDistance > MAX_TRACK_METERS) {
    return null;
  }
  const line = bestLine;

  const origin = offsetPoint(station, bestOffset);
  const metersOff = (point: Coord): number => {
    const offset = offsetMeters(origin, point);
    return Math.hypot(offset.east, offset.north);
  };
  const walk = (step: number): Coord => {
    let at = step < 0 ? bestVertex : bestVertex + 1;
    while (
      metersOff(line[at]) < TANGENT_METERS &&
      at + step >= 0 &&
      at + step < line.length
    ) {
      at += step;
    }
    return line[at];
  };
  const chord = normalize(offsetMeters(walk(-1), walk(1)));
  if (chord === null) {
    return null;
  }
  // A shape runs whichever way it was published, so the ride orients it.
  const forward = chord.east * ride.east + chord.north * ride.north >= 0;
  return {
    origin,
    bearing: forward ? chord : { east: -chord.east, north: -chord.north },
  };
}

function drawnLinesByStation(
  stations: readonly TransitStation[],
  routes: readonly TransitRoute[],
  patterns: readonly TransitPattern[],
  tracks: RouteTracks,
): (readonly Coord[])[][] {
  const perStation: (readonly Coord[])[][] = stations.map(() => []);
  const seen = stations.map(() => new Set<number>());
  for (const pattern of patterns) {
    const route = routes[pattern.routeIndex];
    const drawn =
      route === undefined
        ? undefined
        : tracks.get(routeKey(route.shortName, route.longName));
    if (drawn === undefined) {
      continue;
    }
    for (const station of pattern.stops) {
      if (!seen[station].has(pattern.routeIndex)) {
        seen[station].add(pattern.routeIndex);
        perStation[station].push(...drawn);
      }
    }
  }
  return perStation;
}

export interface EntranceCounts {
  unmatched: string[]; // station ids with no station in the topology
  dropped: number; // entrances at those stations
  split: number;
  sidedByTrack: number;
}

// Separate from the build, which the daily timetable also runs and must stay synchronous.
export async function loadEntrances(
  loaded: readonly LoadedFeed[],
): Promise<Map<string, FeedEntrances>> {
  const byFeed = new Map<string, FeedEntrances>();
  for (const { source, feed } of loaded) {
    if (source.entrances !== undefined) {
      console.error(`transit: reading ${source.name} entrances`);
      byFeed.set(source.id, await source.entrances(feed));
    }
  }
  return byFeed;
}

// Runs after the patterns, since the side rule needs the direction-0 ride.
function placeEntrances(
  loaded: readonly LoadedFeed[],
  byFeed: ReadonlyMap<string, FeedEntrances>,
  stations: TransitStation[],
  stationIndexOf: ReadonlyMap<string, number>,
  routes: readonly TransitRoute[],
  patterns: readonly TransitPattern[],
  tracks: RouteTracks,
): { entrances: TransitEntrance[]; counts: EntranceCounts } {
  const unmatched = new Set<string>();
  for (const { source } of loaded) {
    for (const stationId of byFeed.get(source.id)?.split ?? []) {
      const index = stationIndexOf.get(`${source.id}:${stationId}`);
      if (index === undefined) {
        unmatched.add(`${source.id}:${stationId}`);
      } else {
        stations[index].split = true;
      }
    }
  }

  // Lazy: only split stations (86 of 496) need an axis.
  const bearings = rideBearings(stations, patterns);
  const drawnFor = drawnLinesByStation(stations, routes, patterns, tracks);
  const axes = new Map<number, { axis: TrackAxis; drawn: boolean } | null>();
  const axisOf = (
    index: number,
  ): { axis: TrackAxis; drawn: boolean } | null => {
    const known = axes.get(index);
    if (known !== undefined) {
      return known;
    }
    const ride = bearings[index];
    const station = stations[index];
    const drawn =
      ride === null ? null : trackAxis(station, drawnFor[index], ride);
    let found: { axis: TrackAxis; drawn: boolean } | null = null;
    if (drawn !== null) {
      found = { axis: drawn, drawn: true };
    } else if (ride !== null) {
      found = { axis: { origin: station, bearing: ride }, drawn: false };
    }
    axes.set(index, found);
    return found;
  };

  const entrances: TransitEntrance[] = [];
  let dropped = 0;
  let onTrack = 0;
  for (const { source } of loaded) {
    for (const entrance of byFeed.get(source.id)?.entrances ?? []) {
      const index = stationIndexOf.get(`${source.id}:${entrance.stationId}`);
      if (index === undefined) {
        unmatched.add(`${source.id}:${entrance.stationId}`);
        dropped += 1;
        continue;
      }
      const found = stations[index].split ? axisOf(index) : null;
      if (found?.drawn) {
        onTrack += 1;
      }
      entrances.push({
        lat: entrance.lat,
        lng: entrance.lng,
        station: index,
        sides:
          entrance.sides ??
          (found === null ? BOTH_SIDES : sideMask(found.axis, entrance)),
        kind: entrance.kind,
        entry: entrance.entry,
        exit: entrance.exit,
      });
    }
  }
  entrances.sort(
    (left, right) =>
      left.station - right.station ||
      left.lng - right.lng ||
      left.lat - right.lat,
  );

  return {
    entrances,
    counts: {
      unmatched: [...unmatched].sort(),
      dropped,
      split: stations.filter((station) => station.split).length,
      sidedByTrack: onTrack,
    },
  };
}

// A committed lane the feed has stopped listing though its trains still run, on today's stations.
function carriedPattern(
  lane: TransitPattern,
  committed: TransitTopology,
  indexOfRoute: ReadonlyMap<string, number>,
  stations: readonly RawStation[],
  tables: readonly FeedStationTable[],
): TransitPattern[] {
  const routeId = committed.routes[lane.routeIndex].id;
  const routeIndex = indexOfRoute.get(routeId);
  const table = tables.find(({ source }) =>
    routeId.startsWith(source.routePrefix),
  );
  const own = new Set(table?.stations.map(({ key }) => key));
  const stops = lane.stops.map((stop) => {
    const wanted = committed.stations[stop];
    const { index } = stations.reduce(
      (nearest, station, at) => {
        const meters = own.has(station.key)
          ? haversineMeters(station, wanted)
          : Number.POSITIVE_INFINITY;
        return meters < nearest.meters ? { index: at, meters } : nearest;
      },
      { index: -1, meters: SAME_STOP_METERS },
    );
    return index;
  });
  if (routeIndex === undefined || stops.includes(-1)) {
    console.warn(
      `transit: WARNING lane ${lane.laneId} (${routeId}) still runs, but the feed has dropped its route or a stop; leaving it out`,
    );
    return [];
  } else {
    return [{ ...lane, routeIndex, stops, trips: [] }];
  }
}

// Shared by the topology and the timetable, so the two can't describe different patterns.
export function buildTopology(
  loaded: readonly LoadedFeed[],
  // The timetable passes 0: it must find trips for every lane the committed topology carries.
  minPatternShare: number = MIN_PATTERN_SHARE,
  feedEntrances: ReadonlyMap<string, FeedEntrances> = new Map(),
  tracks: RouteTracks = new Map(),
  complexGroups: readonly ComplexGroup[] = [],
  committed: TransitTopology | null = null, // whose lane ids carry over
  stillRunning: ReadonlySet<number> = new Set(), // kept whatever the feed or share says
): {
  topology: TransitTopology;
  counts: PatternCounts;
  entranceCounts: EntranceCounts;
} {
  // All feeds' routes first, so the table can be ordered by id.
  const feedRouteIds = new Map<string, Map<string, string>>();
  const collected: TransitRoute[] = [];
  for (const { source, feed } of loaded) {
    const artifactOf = new Map<string, string>();
    for (const { route, feedRouteIds: ids } of feedRoutes(feed, source)) {
      collected.push(route);
      for (const id of ids) {
        artifactOf.set(id, route.id);
      }
    }
    feedRouteIds.set(source.id, artifactOf);
  }
  const routes = collected.sort((left, right) => (left.id < right.id ? -1 : 1));
  const indexOfRoute = new Map(routes.map((route, index) => [route.id, index]));

  const perFeed: (FeedStationTable & { routeOfTrip: Map<string, number> })[] =
    [];
  const rawStations: RawStation[] = [];
  const feedOfKey = new Map<string, string>();

  for (const { source, feed } of loaded) {
    // Per feed: four Muni bus route_ids equal BART route_ids.
    const artifactOf = feedRouteIds.get(source.id) ?? new Map<string, string>();
    const routeOfTrip = new Map<string, number>();
    for (const trip of feed.trips) {
      const index = indexOfRoute.get(artifactOf.get(trip.route_id) ?? "");
      if (index !== undefined) {
        routeOfTrip.set(trip.trip_id, index);
      }
    }
    const { stations, stationOfStop } = feedStations(
      feed,
      source,
      new Set(routeOfTrip.keys()),
    );
    for (const station of stations) {
      feedOfKey.set(station.key, source.id);
    }
    rawStations.push(...stations);
    perFeed.push({ source, feed, routeOfTrip, stations, stationOfStop });
  }
  const model = complexModel(perFeed, complexGroups);
  for (const station of rawStations) {
    station.complex = model.complexOf.get(station.key) ?? 0;
  }

  // South to north, west to east, then name, like every other point source.
  rawStations.sort(
    (left, right) =>
      left.lat - right.lat ||
      left.lng - right.lng ||
      (left.name < right.name ? -1 : 1),
  );
  const stationIndexOf = new Map(
    rawStations.map((station, index) => [station.key, index]),
  );
  const displayNameOf = new Map(
    loaded.map(({ source }) => [source.id, source.displayName]),
  );
  const stations: TransitStation[] = rawStations.map(
    ({ key, lat, lng, name, complex, surface }) => {
      const display = displayNameOf.get(feedOfKey.get(key) ?? "");
      return {
        lat,
        lng,
        name: display === undefined ? name : display(name),
        complex,
        surface,
        split: false,
      };
    },
  );

  const raw = new Map<string, RawPattern>();
  for (const { source, feed, routeOfTrip, stationOfStop } of perFeed) {
    const serviceOfTrip = new Map(
      feed.trips.map((trip) => [trip.trip_id, trip.service_id]),
    );
    const directionOfTrip = new Map(
      feed.trips.map((trip) => [trip.trip_id, Number(trip.direction_id) || 0]),
    );
    for (const [tripId, rows] of tripStopTimes(feed)) {
      const routeIndex = routeOfTrip.get(tripId);
      const serviceId = serviceOfTrip.get(tripId);
      if (routeIndex === undefined || serviceId === undefined) {
        continue;
      }
      const departure = toSeconds(rows[0]?.departure_time ?? "");
      if (rows.length < 2 || departure === null) {
        continue;
      }
      const stops: number[] = [];
      const stopNames: string[] = [];
      const offsets: number[] = [];
      let broken = false;
      for (const row of rows) {
        const stationKey = stationOfStop.get(row.stop_id);
        const index =
          stationKey === undefined ? undefined : stationIndexOf.get(stationKey);
        // Departure, not arrival: a rider reaching the platform during a dwell still catches it.
        const at = toSeconds(row.departure_time || row.arrival_time);
        if (index === undefined || at === null) {
          broken = true;
          break;
        }
        // Two curbs merged into one station are one call, or the router could board its own train.
        if (index === stops[stops.length - 1]) {
          continue;
        }
        stops.push(index);
        // The feed's name, not the display name, so a display rename doesn't move the lane id.
        stopNames.push(rawStations[index].name);
        offsets.push(at - departure);
      }
      if (broken || stops.length < 2) {
        continue;
      }

      const direction = directionOfTrip.get(tripId) ?? 0;
      const routeId = routes[routeIndex].id;
      const key = [routeId, direction, ...stops].join(KEY_SEPARATOR);
      let pattern = raw.get(key);
      if (!pattern) {
        pattern = {
          laneId: laneIdOf(routeId, direction, stopNames),
          routeIndex,
          direction,
          stops,
          samples: stops.map(() => []),
          trips: [],
        };
        raw.set(key, pattern);
      }
      offsets.forEach((offset, index) => {
        pattern.samples[index].push(offset);
      });
      pattern.trips.push({
        feedId: source.id,
        tripId,
        serviceKey: `${source.id}:${serviceId}`,
        departure,
      });
    }
  }

  if (committed !== null) {
    keepLaneIds([...raw.values()], routes, rawStations, committed);
  }

  const tripsPerDirection = new Map<string, number>();
  const busiest = new Map<string, number>();
  for (const pattern of raw.values()) {
    const direction = `${pattern.routeIndex}${KEY_SEPARATOR}${pattern.direction}`;
    tripsPerDirection.set(
      direction,
      (tripsPerDirection.get(direction) ?? 0) + pattern.trips.length,
    );
    busiest.set(
      direction,
      Math.max(busiest.get(direction) ?? 0, pattern.trips.length),
    );
  }

  const patterns: TransitPattern[] = [];
  const laneKeys = new Map<number, string>();
  let droppedTrips = 0;
  for (const [key, pattern] of raw) {
    const direction = `${pattern.routeIndex}${KEY_SEPARATOR}${pattern.direction}`;
    const total = tripsPerDirection.get(direction) ?? 1;
    const share = pattern.trips.length / total;
    if (
      share < minPatternShare &&
      pattern.trips.length < (busiest.get(direction) ?? 0) &&
      !stillRunning.has(pattern.laneId)
    ) {
      droppedTrips += pattern.trips.length;
      continue;
    }

    // Medians of close stops can invert, so a running max keeps rides from going backwards.
    let running = 0;
    const offsets = pattern.samples.map((samples) => {
      running = Math.max(running, median(samples));
      return running;
    });
    const { laneId } = pattern;
    // Catches hash collisions and distinct patterns with identical station names.
    const seen = laneKeys.get(laneId);
    if (seen !== undefined && seen !== key) {
      // Warn, not throw: failing would take every other city's daily schedule down too.
      const readable = (text: string): string =>
        text.replaceAll(KEY_SEPARATOR, " · ");
      console.warn(
        `transit: WARNING two patterns hash to lane ${laneId}: ${readable(seen)} and ${readable(key)}; keeping the first and dropping the second`,
      );
      droppedTrips += pattern.trips.length;
      continue;
    }
    laneKeys.set(laneId, key);
    patterns.push({
      laneId,
      routeIndex: pattern.routeIndex,
      direction: pattern.direction,
      stops: pattern.stops,
      offsets,
      trips: pattern.trips,
    });
  }

  if (committed !== null) {
    patterns.push(
      ...committed.patterns
        .filter(
          ({ laneId }) => stillRunning.has(laneId) && !laneKeys.has(laneId),
        )
        .flatMap((lane) =>
          carriedPattern(lane, committed, indexOfRoute, rawStations, perFeed),
        ),
    );
  }

  // By lane id, as the timetable orders them.
  patterns.sort((left, right) => left.laneId - right.laneId);

  const { entrances, counts: entranceCounts } = placeEntrances(
    loaded,
    feedEntrances,
    stations,
    stationIndexOf,
    routes,
    patterns,
    tracks,
  );

  const complexes = [...model.names]
    .map(([id, name]) => ({ id, name }))
    .sort((left, right) => left.id - right.id);
  const transfers: TransitTransfer[] = [];
  for (const { from, to, seconds } of model.transfers) {
    const fromIndex = stationIndexOf.get(from);
    const toIndex = stationIndexOf.get(to);
    if (fromIndex !== undefined && toIndex !== undefined) {
      transfers.push({ from: fromIndex, to: toIndex, seconds });
    }
  }
  transfers.sort((left, right) => left.from - right.from || left.to - right.to);

  return {
    topology: {
      stations,
      entrances,
      routes,
      patterns,
      complexes,
      transfers,
    },
    counts: { raw: raw.size, kept: patterns.length, droppedTrips },
    entranceCounts,
  };
}

export function encodeTopology(topology: TransitTopology): Uint8Array {
  const { stations, entrances, routes, patterns, complexes, transfers } =
    topology;
  if (stations.length > 0xffff) {
    throw new Error(
      `${stations.length} stations: an entrance's station is a u16`,
    );
  }

  let originLng = Number.POSITIVE_INFINITY;
  let originLat = Number.POSITIVE_INFINITY;
  for (const { lat, lng } of stations) {
    originLng = Math.min(originLng, lng);
    originLat = Math.min(originLat, lat);
  }
  if (!Number.isFinite(originLng) || !Number.isFinite(originLat)) {
    originLng = 0;
    originLat = 0;
  }

  const names = [
    ...new Set([
      ...stations.map((station) => station.name),
      ...routes.flatMap((route) => [route.id, route.shortName, route.longName]),
      ...complexes.map((complex) => complex.name),
    ]),
  ].sort();
  if (names.length > 0xffff) {
    throw new Error(`${names.length} names: a route's name id is a u16`);
  }
  const widest = Math.max(0, ...stations.map((station) => station.complex));
  if (widest > 0xffff) {
    throw new Error(`complex id ${widest}: a station's complex id is a u16`);
  }
  const nameIndex = new Map(names.map((name, index) => [name, index]));

  const stopBytes: number[] = [];
  const patternOffsets: number[] = [];
  const scratch = new Uint8Array(10);
  const push = (value: number): void => {
    const end = writeVarint(scratch, 0, value);
    for (let byte = 0; byte < end; byte++) {
      stopBytes.push(scratch[byte]);
    }
  };
  for (const pattern of patterns) {
    patternOffsets.push(stopBytes.length);
    let previous = 0;
    pattern.stops.forEach((station, index) => {
      push(station);
      push(pattern.offsets[index] - previous);
      previous = pattern.offsets[index];
    });
  }
  while (stopBytes.length % 4 !== 0) {
    stopBytes.push(0);
  }
  const stopBlob = Uint8Array.from(stopBytes);

  const stationTable = new Uint8Array(stations.length * STATION_BYTES);
  const stationView = new DataView(stationTable.buffer);
  stations.forEach((station, index) => {
    const record = index * STATION_BYTES;
    stationView.setInt32(
      record,
      Math.round((station.lng - originLng) / COORD_SCALE),
      true,
    );
    stationView.setInt32(
      record + 4,
      Math.round((station.lat - originLat) / COORD_SCALE),
      true,
    );
    stationView.setUint32(record + 8, nameIndex.get(station.name) ?? 0, true);
    stationView.setUint16(record + 12, station.complex, true);
    stationView.setUint8(
      record + 14,
      (station.surface ? SURFACE_FLAG : 0) | (station.split ? SPLIT_FLAG : 0),
    );
  });

  const entranceTable = new Uint8Array(entrances.length * ENTRANCE_BYTES);
  const entranceView = new DataView(entranceTable.buffer);
  entrances.forEach((entrance, index) => {
    const record = index * ENTRANCE_BYTES;
    entranceView.setInt32(
      record,
      Math.round((entrance.lng - originLng) / COORD_SCALE),
      true,
    );
    entranceView.setInt32(
      record + 4,
      Math.round((entrance.lat - originLat) / COORD_SCALE),
      true,
    );
    entranceView.setUint16(record + 8, entrance.station, true);
    entranceView.setUint8(record + 10, entrance.sides);
    entranceView.setUint8(record + 11, ENTRANCE_KINDS.indexOf(entrance.kind));
    entranceView.setUint8(
      record + 12,
      (entrance.entry ? ENTRY_FLAG : 0) | (entrance.exit ? EXIT_FLAG : 0),
    );
    // Entrance name slot, not yet written.
    entranceView.setUint16(record + 14, UNNAMED_ID, true);
  });

  const routeTable = new Uint8Array(routes.length * ROUTE_BYTES);
  const routeView = new DataView(routeTable.buffer);
  routes.forEach((route, index) => {
    const record = index * ROUTE_BYTES;
    routeTable[record] = route.color.red;
    routeTable[record + 1] = route.color.green;
    routeTable[record + 2] = route.color.blue;
    routeTable[record + 3] = route.textColor.red;
    routeTable[record + 4] = route.textColor.green;
    routeTable[record + 5] = route.textColor.blue;
    routeView.setUint16(record + 6, nameIndex.get(route.shortName) ?? 0, true);
    routeView.setUint16(record + 8, nameIndex.get(route.longName) ?? 0, true);
    routeView.setUint16(record + 10, nameIndex.get(route.id) ?? 0, true);
  });

  const patternTable = new Uint8Array(patterns.length * PATTERN_BYTES);
  const patternView = new DataView(patternTable.buffer);
  patterns.forEach((pattern, index) => {
    const record = index * PATTERN_BYTES;
    patternView.setUint32(record, pattern.laneId, true);
    patternView.setUint16(record + 4, pattern.routeIndex, true);
    patternView.setUint8(record + 6, pattern.direction);
    patternView.setUint16(record + 8, pattern.stops.length, true);
    patternView.setUint32(record + 12, patternOffsets[index], true);
  });

  const encoder = new TextEncoder();
  const nameBytes = names.map((name) => encoder.encode(name));
  const nameStarts = new Uint32Array(names.length + 1);
  let nameCursor = 0;
  nameBytes.forEach((bytes, index) => {
    nameStarts[index] = nameCursor;
    nameCursor += bytes.length;
  });
  nameStarts[names.length] = nameCursor;
  const nameTable = new Uint8Array(4 + nameStarts.byteLength + nameCursor);
  new DataView(nameTable.buffer).setUint32(0, names.length, true);
  nameTable.set(new Uint8Array(nameStarts.buffer), 4);
  nameBytes.forEach((bytes, index) => {
    nameTable.set(bytes, 4 + nameStarts.byteLength + nameStarts[index]);
  });

  const transferTable = new Uint8Array(
    8 + complexes.length * COMPLEX_BYTES + transfers.length * TRANSFER_BYTES,
  );
  const transferView = new DataView(transferTable.buffer);
  transferView.setUint32(0, complexes.length, true);
  complexes.forEach((complex, index) => {
    const record = 4 + index * COMPLEX_BYTES;
    transferView.setUint16(record, complex.id, true);
    transferView.setUint32(record + 4, nameIndex.get(complex.name) ?? 0, true);
  });
  const transferStart = 4 + complexes.length * COMPLEX_BYTES;
  transferView.setUint32(transferStart, transfers.length, true);
  transfers.forEach((transfer, index) => {
    const record = transferStart + 4 + index * TRANSFER_BYTES;
    transferView.setUint16(record, transfer.from, true);
    transferView.setUint16(record + 2, transfer.to, true);
    transferView.setUint16(
      record + 4,
      Math.min(0xffff, transfer.seconds ?? 0),
      true,
    );
    transferView.setUint8(
      record + 6,
      transfer.seconds === null ? 0 : PUBLISHED_FLAG,
    );
  });

  const stationOffset = HEADER_BYTES;
  const entranceOffset = stationOffset + stationTable.length;
  const routeOffset = entranceOffset + entranceTable.length;
  const patternOffset = routeOffset + routeTable.length;
  const stopOffset = patternOffset + patternTable.length;
  const nameOffset = stopOffset + stopBlob.length;
  const transferOffset = Math.ceil((nameOffset + nameTable.length) / 4) * 4;
  const total = transferOffset + transferTable.length;

  const bytes = new Uint8Array(total);
  const view = new DataView(bytes.buffer);
  for (let index = 0; index < 4; index++) {
    bytes[index] = TRANSIT_MAGIC.charCodeAt(index);
  }
  view.setUint16(4, TRANSIT_FORMAT, true);
  view.setUint16(6, HEADER_BYTES, true);
  view.setUint32(8, stations.length, true);
  view.setUint32(12, routes.length, true);
  view.setUint32(16, patterns.length, true);
  view.setUint32(20, stopBlob.length, true);
  view.setFloat64(24, originLng, true);
  view.setFloat64(32, originLat, true);
  view.setFloat64(40, COORD_SCALE, true);
  view.setUint32(48, nameOffset, true);
  view.setUint32(52, total, true);
  view.setUint32(56, entrances.length, true);
  view.setUint32(60, transferOffset, true);
  bytes.set(stationTable, stationOffset);
  bytes.set(entranceTable, entranceOffset);
  bytes.set(routeTable, routeOffset);
  bytes.set(patternTable, patternOffset);
  bytes.set(stopBlob, stopOffset);
  bytes.set(nameTable, nameOffset);
  bytes.set(transferTable, transferOffset);
  return bytes;
}

// `trips` comes back empty: the artifact carries no schedule.
export function decodeTopology(bytes: Uint8Array): TransitTopology {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const magic = String.fromCharCode(bytes[0], bytes[1], bytes[2], bytes[3]);
  const version = view.getUint16(4, true);
  if (magic !== TRANSIT_MAGIC || version !== TRANSIT_FORMAT) {
    throw new Error(`not a v${TRANSIT_FORMAT} transit topology`);
  }
  const stationCount = view.getUint32(8, true);
  const routeCount = view.getUint32(12, true);
  const patternCount = view.getUint32(16, true);
  const entranceCount = view.getUint32(56, true);
  const originLng = view.getFloat64(24, true);
  const originLat = view.getFloat64(32, true);
  const scale = view.getFloat64(40, true);
  const nameOffset = view.getUint32(48, true);

  const nameCount = view.getUint32(nameOffset, true);
  const nameBlob = nameOffset + 4 + (nameCount + 1) * 4;
  const decoder = new TextDecoder();
  const names: string[] = [];
  for (let index = 0; index < nameCount; index++) {
    const start = view.getUint32(nameOffset + 4 + index * 4, true);
    const end = view.getUint32(nameOffset + 8 + index * 4, true);
    names.push(
      decoder.decode(bytes.subarray(nameBlob + start, nameBlob + end)),
    );
  }

  const stationOffset = HEADER_BYTES;
  const stations: TransitStation[] = [];
  for (let index = 0; index < stationCount; index++) {
    const record = stationOffset + index * STATION_BYTES;
    stations.push({
      lng: originLng + view.getInt32(record, true) * scale,
      lat: originLat + view.getInt32(record + 4, true) * scale,
      name: names[view.getUint32(record + 8, true)] ?? "",
      complex: view.getUint16(record + 12, true),
      surface: (view.getUint8(record + 14) & SURFACE_FLAG) !== 0,
      split: (view.getUint8(record + 14) & SPLIT_FLAG) !== 0,
    });
  }

  const entranceOffset = stationOffset + stationCount * STATION_BYTES;
  const entrances: TransitEntrance[] = [];
  for (let index = 0; index < entranceCount; index++) {
    const record = entranceOffset + index * ENTRANCE_BYTES;
    const flags = view.getUint8(record + 12);
    entrances.push({
      lng: originLng + view.getInt32(record, true) * scale,
      lat: originLat + view.getInt32(record + 4, true) * scale,
      station: view.getUint16(record + 8, true),
      sides: view.getUint8(record + 10),
      kind: ENTRANCE_KINDS[view.getUint8(record + 11)],
      entry: (flags & ENTRY_FLAG) !== 0,
      exit: (flags & EXIT_FLAG) !== 0,
    });
  }

  const routeOffset = entranceOffset + entranceCount * ENTRANCE_BYTES;
  const routes: TransitRoute[] = [];
  for (let index = 0; index < routeCount; index++) {
    const record = routeOffset + index * ROUTE_BYTES;
    routes.push({
      color: {
        red: bytes[record],
        green: bytes[record + 1],
        blue: bytes[record + 2],
      },
      textColor: {
        red: bytes[record + 3],
        green: bytes[record + 4],
        blue: bytes[record + 5],
      },
      shortName: names[view.getUint16(record + 6, true)] ?? "",
      longName: names[view.getUint16(record + 8, true)] ?? "",
      id: names[view.getUint16(record + 10, true)] ?? "",
    });
  }

  const patternOffset = routeOffset + routeCount * ROUTE_BYTES;
  const stopOffset = patternOffset + patternCount * PATTERN_BYTES;
  const patterns: TransitPattern[] = [];
  for (let index = 0; index < patternCount; index++) {
    const record = patternOffset + index * PATTERN_BYTES;
    const stopCount = view.getUint16(record + 8, true);
    const cursor: Cursor = {
      offset: stopOffset + view.getUint32(record + 12, true),
    };
    const stops: number[] = [];
    const offsets: number[] = [];
    let at = 0;
    for (let stop = 0; stop < stopCount; stop++) {
      stops.push(readUnsignedVarint(bytes, cursor));
      at += readUnsignedVarint(bytes, cursor);
      offsets.push(at);
    }
    patterns.push({
      laneId: view.getUint32(record, true),
      routeIndex: view.getUint16(record + 4, true),
      direction: view.getUint8(record + 6),
      stops,
      offsets,
      trips: [],
    });
  }

  // 0 in a file written before the transfer section.
  const transferOffset = view.getUint32(60, true);
  const complexes: TransitComplex[] = [];
  const transfers: TransitTransfer[] = [];
  if (transferOffset !== 0) {
    const complexCount = view.getUint32(transferOffset, true);
    for (let index = 0; index < complexCount; index++) {
      const record = transferOffset + 4 + index * COMPLEX_BYTES;
      complexes.push({
        id: view.getUint16(record, true),
        name: names[view.getUint32(record + 4, true)] ?? "",
      });
    }
    const transferStart = transferOffset + 4 + complexCount * COMPLEX_BYTES;
    const transferCount = view.getUint32(transferStart, true);
    for (let index = 0; index < transferCount; index++) {
      const record = transferStart + 4 + index * TRANSFER_BYTES;
      const published = (view.getUint8(record + 6) & PUBLISHED_FLAG) !== 0;
      transfers.push({
        from: view.getUint16(record, true),
        to: view.getUint16(record + 2, true),
        seconds: published ? view.getUint16(record + 4, true) : null,
      });
    }
  }

  return { stations, entrances, routes, patterns, complexes, transfers };
}

export async function buildTransit(cityId: string): Promise<void> {
  const started = performance.now();
  await mkdir(TRANSIT_DIR, { recursive: true });
  const path = join(TRANSIT_DIR, `${cityId}.bin`);
  const committed = existsSync(path)
    ? decodeTopology(new Uint8Array(readFileSync(path)))
    : null;
  const loaded = await loadFeeds(cityId);
  // Imported here because the timetable imports this module.
  const { runningLanes } = await import("./transit-schedule");
  const { topology, counts, entranceCounts } = buildTopology(
    loaded,
    MIN_PATTERN_SHARE,
    await loadEntrances(loaded),
    readRouteTracks(cityId),
    await loadComplexGroups(loaded),
    committed,
    committed === null
      ? undefined
      : await runningLanes(cityId, loaded, committed),
  );
  const bytes = encodeTopology(topology);
  await writeFile(path, bytes);

  const { stations, entrances, routes, patterns, transfers } = topology;
  for (const complex of topology.complexes) {
    const members = stations.filter(
      (station) => station.complex === complex.id,
    );
    console.error(
      `  complex ${complex.id} "${complex.name}": ${members.map(({ name }) => name).join(", ")}`,
    );
  }
  routes.forEach((route, index) => {
    const mine = patterns.filter((pattern) => pattern.routeIndex === index);
    const stops = new Set(mine.flatMap((pattern) => [...pattern.stops]));
    console.error(
      `  ${route.shortName} (${route.id}): ${mine.length} pattern(s) over ${stops.size} stations`,
    );
  });
  const surface = stations.filter((station) => station.surface).length;
  const complexes = new Set(
    stations.map(({ complex }) => complex).filter((complex) => complex !== 0),
  );
  if (entranceCounts.unmatched.length > 0) {
    console.error(
      `  ${entranceCounts.unmatched.length} station id(s) the feeds do not carry, ` +
        `${entranceCounts.dropped} entrance(s) dropped: ` +
        entranceCounts.unmatched.join(", "),
    );
  }
  const seconds = ((performance.now() - started) / 1000).toFixed(1);
  console.error(
    `transit: ${cityId} ${routes.length} routes, ${stations.length} stations ` +
      `(${surface} at street level, ${complexes.size} transfer complexes, ` +
      `${transfers.length} transfer pairs ` +
      `(${transfers.filter(({ seconds }) => seconds === null).length} unpublished), ` +
      `${entranceCounts.split} split by direction), ` +
      `${entrances.length} entrances ` +
      `(${entranceCounts.sidedByTrack} sided against drawn track), ` +
      `${patterns.length} of ${counts.raw} patterns kept ` +
      `(${counts.droppedTrips} trips on the dropped ones), ` +
      `${bytes.length} bytes in ${seconds}s, sha256 ` +
      `${createHash("sha256").update(bytes).digest("hex").slice(0, 16)}`,
  );
}

if (import.meta.main) {
  const { values } = parseArgs({ options: { city: { type: "string" } } });
  for (const cityId of values.city === undefined
    ? TRANSIT_CITIES
    : [values.city]) {
    await buildTransit(cityId);
  }
}
