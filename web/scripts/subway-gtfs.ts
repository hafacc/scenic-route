// Display only. Not clipped to the land mask: BART's tube crosses open water and runs far outside it.

import { createHash } from "node:crypto";
import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";
import type { GtfsFeed, GtfsRow } from "./gtfs";
import { DATA_DIR } from "./paths";
import type { Coord } from "./socrata";
import {
  centroid,
  chooseLines,
  clusterByName,
  encodeSubway,
  parseColor,
  type Rgb,
  type ShapeVariant,
  type TransitRoute,
  type TransitStation,
} from "./subway-format";
import {
  cityComplexes,
  keepsRoute,
  loadComplexGroups,
  loadFeeds,
  type TransitFeedSource,
} from "./transit";

const SUBWAY_DIR = join(DATA_DIR, "subway");

// The GTFS spec's defaults for a route publishing no color.
const DEFAULT_ROUTE_COLOR = "FFFFFF";
const DEFAULT_TEXT_COLOR = "000000";

// `routeIds` is plural because BART splits each line into a route_id per direction.
interface FeedRoute {
  id: string;
  shortName: string;
  longName: string;
  color: Rgb;
  textColor: Rgb;
  routeIds: string[];
  variants: ShapeVariant[];
}

function readShapes(feed: GtfsFeed): Map<string, Coord[]> {
  const ordered = new Map<string, { sequence: number; point: Coord }[]>();
  for (const row of feed.shapes) {
    const entry = {
      sequence: Number(row.shape_pt_sequence),
      point: { lat: Number(row.shape_pt_lat), lng: Number(row.shape_pt_lon) },
    };
    const existing = ordered.get(row.shape_id);
    if (existing) {
      existing.push(entry);
    } else {
      ordered.set(row.shape_id, [entry]);
    }
  }
  const shapes = new Map<string, Coord[]>();
  for (const [shapeId, entries] of ordered) {
    entries.sort((left, right) => left.sequence - right.sequence);
    shapes.set(
      shapeId,
      entries.map((entry) => entry.point),
    );
  }
  return shapes;
}

// A shape used by any primary trip counts as primary.
function shapeVariants(
  feed: GtfsFeed,
  shapes: ReadonlyMap<string, Coord[]>,
  routeIds: readonly string[],
  isPrimary: (trip: GtfsRow) => boolean,
): ShapeVariant[] {
  const wanted = new Set(routeIds);
  const counted = new Map<string, { primary: boolean; trips: number }>();
  for (const trip of feed.trips) {
    if (!wanted.has(trip.route_id) || trip.shape_id === "") {
      continue;
    }
    const seen = counted.get(trip.shape_id);
    if (seen) {
      seen.trips += 1;
      seen.primary ||= isPrimary(trip);
    } else {
      counted.set(trip.shape_id, { primary: isPrimary(trip), trips: 1 });
    }
  }

  const variants: ShapeVariant[] = [];
  for (const [shapeId, { primary, trips }] of counted) {
    const points = shapes.get(shapeId);
    if (!points || points.length < 2) {
      continue;
    }
    variants.push({
      shapeId,
      primary,
      trips,
      lines: [points],
    });
  }
  return variants;
}

// Legend order: the feed publishes no route_sort_order.
function muniRoutes(feed: GtfsFeed, source: TransitFeedSource): FeedRoute[] {
  const shapes = readShapes(feed);
  const rows = feed.routes
    .filter((row) => keepsRoute(source, row))
    .sort(
      (left, right) =>
        Number(left.route_type) - Number(right.route_type) ||
        (left.route_short_name < right.route_short_name ? -1 : 1),
    );
  return rows.map((row) => ({
    id: `${source.routePrefix}${row.route_id}`,
    shortName: row.route_short_name?.trim() ?? "",
    longName: row.route_long_name?.trim() ?? "",
    color: parseColor(row.route_color ?? "", DEFAULT_ROUTE_COLOR),
    textColor: parseColor(row.route_text_color ?? "", DEFAULT_TEXT_COLOR),
    routeIds: [row.route_id],
    variants: shapeVariants(
      feed,
      shapes,
      [row.route_id],
      (trip) => trip.direction_id === "0",
    ),
  }));
}

// Numeric where both are (BART's "2" before "10"), else as text (MetroLink's "19875B").
export function compareRouteIds(left: string, right: string): number {
  const leftNumber = Number(left);
  const rightNumber = Number(right);
  if (
    left !== "" &&
    right !== "" &&
    Number.isFinite(leftNumber) &&
    Number.isFinite(rightNumber)
  ) {
    return leftNumber - rightNumber;
  } else {
    return left < right ? -1 : left > right ? 1 : 0;
  }
}

// Which of a route's trips are primary, given its trips and its lowest route_id.
type PrimaryRule = (
  trips: readonly GtfsRow[],
  primaryRouteId: string,
) => (trip: GtfsRow) => boolean;

// BART's lowest route_id is one direction of the line.
const primaryRouteTrips: PrimaryRule = (_trips, primaryRouteId) => (trip) =>
  trip.route_id === primaryRouteId;

// MetroLink's route_ids are service periods, each running short turns both ways over one track.
export const busiestShapeTrips: PrimaryRule = (trips) => {
  const counts = new Map<string, number>();
  for (const trip of trips) {
    if (trip.direction_id === "0" && trip.shape_id !== "") {
      counts.set(trip.shape_id, (counts.get(trip.shape_id) ?? 0) + 1);
    }
  }
  let busiest = "";
  let most = 0;
  for (const [shapeId, count] of counts) {
    if (count > most || (count === most && shapeId < busiest)) {
      busiest = shapeId;
      most = count;
    }
  }
  return (trip) => trip.shape_id === busiest;
};

// One route per `groupKey`, as the routing ingest folds them, so the two files' route ids agree.
export function groupedRoutes(
  feed: GtfsFeed,
  source: TransitFeedSource,
  primaryRule: PrimaryRule = primaryRouteTrips,
): FeedRoute[] {
  const shapes = readShapes(feed);
  const byKey = new Map<string, GtfsRow[]>();
  for (const row of feed.routes) {
    if (!keepsRoute(source, row)) {
      continue;
    }
    const key = source.groupKey(row);
    const group = byKey.get(key);
    if (group) {
      group.push(row);
    } else {
      byKey.set(key, [row]);
    }
  }

  const routes: FeedRoute[] = [];
  for (const [key, group] of byKey) {
    const ordered = [...group].sort((left, right) =>
      compareRouteIds(left.route_id, right.route_id),
    );
    const [primary] = ordered;
    const routeIds = ordered.map((row) => row.route_id);
    const wanted = new Set(routeIds);
    const isPrimary = primaryRule(
      feed.trips.filter((trip) => wanted.has(trip.route_id)),
      primary.route_id,
    );
    routes.push({
      id: `${source.routePrefix}${key}`,
      shortName:
        key === primary.route_id
          ? (primary.route_short_name?.trim() ?? "")
          : key,
      longName: primary.route_long_name?.trim() ?? "",
      color: parseColor(primary.route_color ?? "", DEFAULT_ROUTE_COLOR),
      textColor: parseColor(primary.route_text_color ?? "", DEFAULT_TEXT_COLOR),
      routeIds,
      variants: shapeVariants(feed, shapes, routeIds, isPrimary),
    });
  }
  return routes.sort((left, right) =>
    compareRouteIds(left.routeIds[0], right.routeIds[0]),
  );
}

interface DisplayFeed {
  feedId: string; // a routing feed of the same city
  routes: (feed: GtfsFeed, source: TransitFeedSource) => FeedRoute[];
}

// Each city's drawn feeds, in legend order.
const DISPLAY_FEEDS: Readonly<Record<string, readonly DisplayFeed[]>> = {
  sf: [
    { feedId: "muni", routes: muniRoutes },
    { feedId: "bart", routes: groupedRoutes },
  ],
  stl: [
    {
      feedId: "metrolink",
      routes: (feed, source) => groupedRoutes(feed, source, busiestShapeTrips),
    },
  ],
  phl: [
    {
      feedId: "septa",
      routes: (feed, source) => groupedRoutes(feed, source, busiestShapeTrips),
    },
    {
      feedId: "patco",
      routes: (feed, source) => groupedRoutes(feed, source, busiestShapeTrips),
    },
  ],
};

// Routes come from the schedule, not drawn shapes; Muni has no parent_station, so stops stand in.
function feedStations(
  feed: GtfsFeed,
  routeOfTrip: ReadonlyMap<string, number>,
  complexOf: (stationId: string) => number,
  displayName: (feedName: string) => string = (feedName) => feedName,
): TransitStation[] {
  const stopRow = new Map(feed.stops.map((stop) => [stop.stop_id, stop]));
  const masks = new Map<string, number>();
  for (const time of feed.stopTimes) {
    const route = routeOfTrip.get(time.trip_id);
    const stop = stopRow.get(time.stop_id);
    if (route === undefined || stop === undefined) {
      continue;
    }
    const stationId = stop.parent_station?.trim() || stop.stop_id;
    masks.set(stationId, (masks.get(stationId) ?? 0) | (1 << route));
  }

  const stations: TransitStation[] = [];
  for (const [stationId, routeMask] of masks) {
    const row = stopRow.get(stationId);
    const lat = Number(row?.stop_lat);
    const lng = Number(row?.stop_lon);
    if (row === undefined || !Number.isFinite(lat) || !Number.isFinite(lng)) {
      console.error(`  station ${stationId}: no coordinate, dropped`);
      continue;
    }
    stations.push({
      lat,
      lng,
      name: displayName(row.stop_name?.trim() ?? ""),
      routeMask,
      complex: complexOf(stationId),
    });
  }
  return stations;
}

// Across agencies, so a same-named Muni stop and BART station on one corner are one marker.
function mergeStations(stations: readonly TransitStation[]): TransitStation[] {
  const merged = clusterByName(stations).map((cluster) => {
    const ids = cluster
      .map(({ complex }) => complex)
      .filter((complex) => complex !== 0);
    return {
      ...centroid(cluster),
      name: cluster[0].name,
      routeMask: cluster.reduce((mask, one) => mask | one.routeMask, 0),
      complex: ids.length === 0 ? 0 : Math.min(...ids),
    };
  });

  return merged.sort(
    (left, right) =>
      left.lat - right.lat ||
      left.lng - right.lng ||
      (left.name < right.name ? -1 : 1),
  );
}

// `routes` must be this feed's only: route_ids collide across feeds (Muni bus 1 vs BART Yellow).
function tripRouteIndex(
  feed: GtfsFeed,
  routes: readonly FeedRoute[],
  indexOf: ReadonlyMap<string, number>,
): Map<string, number> {
  const byFeedRoute = new Map<string, number>();
  for (const route of routes) {
    const index = indexOf.get(route.id);
    if (index === undefined) {
      continue;
    }
    for (const feedRouteId of route.routeIds) {
      byFeedRoute.set(feedRouteId, index);
    }
  }
  const trips = new Map<string, number>();
  for (const trip of feed.trips) {
    const index = byFeedRoute.get(trip.route_id);
    if (index !== undefined) {
      trips.set(trip.trip_id, index);
    }
  }
  return trips;
}

async function ingestSubway(cityId: string): Promise<void> {
  const displayFeeds = DISPLAY_FEEDS[cityId];
  if (displayFeeds === undefined) {
    throw new Error(
      `no display feeds for ${cityId}; known: ${Object.keys(DISPLAY_FEEDS).join(", ")}`,
    );
  }
  const started = performance.now();
  await mkdir(SUBWAY_DIR, { recursive: true });

  // The routing ingest's feeds and complex model, so both files carry the same complex ids.
  const loaded = await loadFeeds(cityId);
  const { complexOf } = cityComplexes(loaded, await loadComplexGroups(loaded));
  const drawn = displayFeeds.map(({ feedId, routes: routesOf }) => {
    const found = loaded.find(({ source }) => source.id === feedId);
    if (found === undefined) {
      throw new Error(`no ${feedId} feed for ${cityId}`);
    }
    return { ...found, feedRoutes: routesOf(found.feed, found.source) };
  });

  const routes: TransitRoute[] = [];
  for (const route of drawn.flatMap(({ feedRoutes }) => feedRoutes)) {
    const lines = chooseLines(route.variants);
    if (lines.length === 0) {
      console.error(`  ${route.shortName}: no shape to draw, dropped`);
      continue;
    }
    routes.push({
      id: route.id,
      shortName: route.shortName,
      longName: route.longName,
      color: route.color,
      textColor: route.textColor,
      sortOrder: routes.length,
      lines,
    });
  }

  const indexOf = new Map(routes.map((route, index) => [route.id, index]));
  const stations = mergeStations(
    drawn.flatMap(({ source, feed, feedRoutes }) =>
      feedStations(
        feed,
        tripRouteIndex(feed, feedRoutes, indexOf),
        (stationId) => complexOf(source.id, stationId),
        source.displayName,
      ),
    ),
  );

  const bytes = encodeSubway(routes, stations);
  const file = `${cityId}.bin`;
  await writeFile(join(SUBWAY_DIR, file), bytes);

  let lines = 0;
  let vertices = 0;
  for (let index = 0; index < routes.length; index++) {
    const route = routes[index];
    lines += route.lines.length;
    const counts = route.lines.map((line) => line.length);
    vertices += counts.reduce((total, count) => total + count, 0);
    const hex = (color: Rgb): string =>
      [color.red, color.green, color.blue]
        .map((channel) => channel.toString(16).padStart(2, "0"))
        .join("");
    const called = stations.filter(
      (station) => (station.routeMask & (1 << index)) !== 0,
    ).length;
    console.error(
      `  ${route.shortName} (${route.id}) #${hex(route.color)} ${route.longName}: ` +
        `${counts.length} line(s), ${counts.join("+")} vertices, ${called} stations`,
    );
  }
  const seconds = ((performance.now() - started) / 1000).toFixed(1);
  const kib = (bytes.length / 1024).toFixed(1);
  console.error(
    `subway: ${routes.length} routes, ${lines} lines, ${vertices} vertices, ` +
      `${stations.length} stations, ${kib} KiB in ${seconds}s, sha256 ` +
      `${createHash("sha256").update(bytes).digest("hex").slice(0, 16)}`,
  );
}

if (import.meta.main) {
  // Flags belong to scripts/cache.ts.
  const city = process.argv
    .slice(2)
    .find((argument) => !argument.startsWith("--"));
  await ingestSubway(city ?? "sf");
}
