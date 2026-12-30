// City café licenses merged with OSM outdoor_seating=yes, which covers cafés the licenses miss.

import { createHash } from "node:crypto";
import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { encodePoints, haversineMeters, type NamedPoint } from "./geometry";
import { type LandContext, loadLandContext } from "./land";
import type { SourceFile } from "./manifest";
import { fetchOutdoorSeating, type OsmSeating } from "./overpass";
import { DATA_DIR } from "./paths";
import { fetchPhlStreets } from "./phl";
import { PHL_SERVICES, phlLayer } from "./phl-land";
import { nearestOn } from "./phl-suburbs";
import type { Coord } from "./socrata";
import { NYC_OPEN_DATA } from "./socrata";

const DINING_DIR = join(DATA_DIR, "dining");
const DINING_MAGIC = "DINE";
const DINING_FORMAT = 1;
const DINING_DATASET = "fpeh-f7ci"; // Dining Out NYC sidewalk/roadway café licenses
const DINING_COUNT = 1500; // a floor; ~1,549 licenses at the last refresh
// An OSM café this close to a licensed one is the same establishment; the license record wins.
const OSM_SEATING_DEDUP_METERS = 30;

interface DiningRow {
  latitude?: string;
  longitude?: string;
  assumed_name_s?: string; // the DBA
  business_legal_name?: string;
}

function toPoints(
  rows: DiningRow[],
  onLand: (coord: Coord) => boolean,
): NamedPoint[] {
  const points: NamedPoint[] = [];
  for (const row of rows) {
    const lat = Number.parseFloat(row.latitude ?? "");
    const lng = Number.parseFloat(row.longitude ?? "");
    // Some rows carry blank or 0/0 coordinates.
    if (
      !Number.isFinite(lat) ||
      !Number.isFinite(lng) ||
      lat === 0 ||
      lng === 0
    ) {
      continue;
    }
    const name =
      row.assumed_name_s?.trim() || row.business_legal_name?.trim() || "";
    const point = { lat, lng, name };
    if (onLand(point)) {
      points.push(point);
    }
  }
  return points;
}

// Both sets are thousands of points, so a direct scan beats building an index.
function dedupOsm(osm: OsmSeating[], licensed: NamedPoint[]): NamedPoint[] {
  return osm
    .filter(
      (point) =>
        !licensed.some(
          (existing) =>
            haversineMeters(point, existing) <= OSM_SEATING_DEDUP_METERS,
        ),
    )
    .map((point) => ({ lat: point.lat, lng: point.lng, name: point.name }));
}

async function nycLicenses(land: LandContext): Promise<NamedPoint[]> {
  // `*` because the disk cache keys on the query, so a narrower select would refetch per column.
  const rows = await NYC_OPEN_DATA.dataset<DiningRow>(
    DINING_DATASET,
    { $select: "*" },
    DINING_COUNT,
  );
  return toPoints(rows, land.onLand);
}

const PHL_LICENSE_FLOOR = 250; // 334 active sidewalk cafes and streeteries on 2026-12-29

// A license sits in the middle of its lot, often nearer the side street than its own.
const PHL_LOT_METERS = 60;

/** The street of an address such as "901-03 SOUTH ST". */
export function streetOfAddress(address: string): string {
  return address.replace(/^\d+[A-Z]?(-\d+)?( 1\/2)?\s+/, "").trim();
}

function ontoStreet(
  point: NamedPoint,
  streets: readonly Coord[][],
): NamedPoint {
  let nearest = point;
  let shortest = PHL_LOT_METERS;
  for (const points of streets) {
    const [lng, lat] = nearestOn(
      points.map((at) => [at.lng, at.lat]),
      [point.lng, point.lat],
    );
    const meters = haversineMeters(point, { lat, lng });
    if (meters < shortest) {
      shortest = meters;
      nearest = { ...point, lat, lng };
    }
  }
  return nearest;
}

async function phlLicenses(land: LandContext): Promise<NamedPoint[]> {
  const rows = await phlLayer<{
    ADDRESS?: string | null;
    BUSINESS_NAME?: string | null;
  }>({
    cacheName: "phl-sidewalk-cafes",
    service: `${PHL_SERVICES}/SidewalkCafes_and_Streeteries_Public/FeatureServer/0`,
    where: "LICENSESTATUS='Active'",
    outFields: "OBJECTID,ADDRESS,BUSINESS_NAME",
    floor: PHL_LICENSE_FLOOR,
  });
  const streets = new Map<string, Coord[][]>();
  for (const { name, points } of await fetchPhlStreets()) {
    streets.set(name, [...(streets.get(name) ?? []), points]);
  }
  return rows.flatMap(({ geometry, properties }): NamedPoint[] => {
    if (geometry?.type !== "Point") {
      return [];
    }
    const [lng, lat] = geometry.coordinates;
    const point = { lat, lng, name: (properties?.BUSINESS_NAME ?? "").trim() };
    const street = streetOfAddress(properties?.ADDRESS ?? "");
    return land.onLand(point)
      ? [ontoStreet(point, streets.get(street) ?? [])]
      : [];
  });
}

// A city with no source throws: another's rows would clip to nothing and publish an empty artifact.
const LICENSES_BY_CITY: Readonly<
  Record<string, (land: LandContext) => Promise<NamedPoint[]>>
> = { nyc: nycLicenses, phl: phlLicenses };

export async function ingestDining(
  cityId: string,
  land: LandContext,
): Promise<SourceFile> {
  const fetchLicenses = LICENSES_BY_CITY[cityId];
  if (fetchLicenses === undefined) {
    throw new Error(`no outdoor dining source for ${cityId}`);
  }

  const started = performance.now();
  await mkdir(DINING_DIR, { recursive: true });

  const licensed = await fetchLicenses(land);

  const { south, west, north, east } = land.box;
  const osmRaw = await fetchOutdoorSeating(south, west, north, east);
  const osmOnLand = osmRaw.filter(land.onLand);
  const osm = dedupOsm(osmOnLand, licensed);
  const points = [...licensed, ...osm];

  const bytes = encodePoints(DINING_MAGIC, DINING_FORMAT, points);
  const file = `${cityId}.bin`;
  await writeFile(join(DINING_DIR, file), bytes);

  const seconds = ((performance.now() - started) / 1000).toFixed(1);
  const kib = (bytes.length / 1024).toFixed(1);
  console.error(
    `dining: licenses ${licensed.length} on land, OSM ${osmRaw.length} fetched / ${osmOnLand.length} on land / ${osm.length} kept after dedup, ${points.length} total, ${kib} KiB in ${seconds}s`,
  );
  return {
    file,
    format: DINING_FORMAT,
    count: points.length,
    bytes: bytes.length,
    sha256: createHash("sha256").update(bytes).digest("hex"),
  };
}

if (import.meta.main) {
  const cityId = process.argv[2] ?? "nyc";
  await ingestDining(cityId, await loadLandContext(cityId));
}
