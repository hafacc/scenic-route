// Tax-lot points by land-use class, for the commercial overlay: NYC's PLUTO, Philadelphia's land-use map. Layout: scripts/README.md.

import { createHash } from "node:crypto";
import { mkdir, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { type ClassifiedPoint, encodeClassifiedPoints } from "./geometry";
import { type LandContext, loadLandContext } from "./land";
import type { SourceFile } from "./manifest";
import { DATA_DIR } from "./paths";
import { landUsePolygons } from "./phl";
import type { Coord } from "./socrata";
import { NYC_OPEN_DATA } from "./socrata";

const LANDUSE_DIR = join(DATA_DIR, "landuse");
const LANDUSE_MAGIC = "PLUT";
const LANDUSE_FORMAT = 1;
const LANDUSE_DATASET = "64uk-42ks"; // PLUTO Primary Land Use Tax Lot Output
const LANDUSE_COUNT = 860_000; // a floor, not an exact count
// 1-3 residential, 4 mixed, 5 commercial; 6..11 (industrial, open space, vacant...) never matter.
const MIN_CLASS = 1;
const MAX_CLASS = 5;

interface LandUseRow {
  landuse?: string; // "01".."11"
  latitude?: string;
  longitude?: string;
}

function toPoints(
  rows: LandUseRow[],
  onLand: (coord: Coord) => boolean,
): ClassifiedPoint[] {
  const points: ClassifiedPoint[] = [];
  for (const row of rows) {
    const klass = Number.parseInt(row.landuse ?? "", 10);
    if (!Number.isInteger(klass) || klass < MIN_CLASS || klass > MAX_CLASS) {
      continue;
    }
    const lat = Number.parseFloat(row.latitude ?? "");
    const lng = Number.parseFloat(row.longitude ?? "");
    // Some lots carry blank or 0/0 coordinates.
    if (
      !Number.isFinite(lat) ||
      !Number.isFinite(lng) ||
      lat === 0 ||
      lng === 0
    ) {
      continue;
    }
    const point = { lat, lng, klass };
    if (onLand(point)) {
      points.push(point);
    }
  }
  return points;
}

interface Lots {
  fetched: number;
  points: ClassifiedPoint[];
}

async function nycLots(land: LandContext): Promise<Lots> {
  const rows = await NYC_OPEN_DATA.dataset<LandUseRow>(
    LANDUSE_DATASET,
    { $select: "landuse, latitude, longitude" },
    LANDUSE_COUNT,
  );
  return { fetched: rows.length, points: toPoints(rows, land.onLand) };
}

// Philadelphia's codes as the PLUTO class of the same meaning: low, medium and high density homes,
// homes over shops, then consumer and office commerce.
const PHL_CLASSES: Readonly<Record<number, number>> = {
  11: 1,
  12: 2,
  13: 3,
  23: 4,
  21: 5,
  22: 5,
};
const PHL_LOT_FLOOR = 530_000; // 540,870 on 2026-12-29

async function phlLots(land: LandContext): Promise<Lots> {
  const points: ClassifiedPoint[] = [];
  let fetched = 0;
  for await (const { code, parts } of landUsePolygons(
    Object.keys(PHL_CLASSES).map(Number),
    PHL_LOT_FLOOR,
  )) {
    fetched += 1;
    const outer = parts[0]?.[0];
    if (outer === undefined) {
      continue;
    }
    const lats = outer.map(({ lat }) => lat);
    const lngs = outer.map(({ lng }) => lng);
    const point = {
      lat: (Math.min(...lats) + Math.max(...lats)) / 2,
      lng: (Math.min(...lngs) + Math.max(...lngs)) / 2,
      klass: PHL_CLASSES[code],
    };
    if (land.onLand(point)) {
      points.push(point);
    }
  }
  return { fetched, points };
}

// A city with no source throws: another's rows would clip to nothing and publish an empty artifact.
const LOTS_BY_CITY: Readonly<
  Record<string, (land: LandContext) => Promise<Lots>>
> = { nyc: nycLots, phl: phlLots };

export async function ingestLandUse(
  cityId: string,
  land: LandContext,
): Promise<SourceFile> {
  const fetchLots = LOTS_BY_CITY[cityId];
  if (fetchLots === undefined) {
    throw new Error(`no land use source for ${cityId}`);
  }

  const started = performance.now();
  await mkdir(LANDUSE_DIR, { recursive: true });

  const { fetched, points } = await fetchLots(land);

  const bytes = encodeClassifiedPoints(LANDUSE_MAGIC, LANDUSE_FORMAT, points);
  const file = `${cityId}.bin`;
  await writeFile(join(LANDUSE_DIR, file), bytes);

  let commercial = 0;
  for (const { klass } of points) {
    if (klass >= 4) {
      commercial += 1;
    }
  }
  const seconds = ((performance.now() - started) / 1000).toFixed(1);
  const kib = (bytes.length / 1024).toFixed(1);
  console.error(
    `landuse: ${fetched} lots fetched, ${points.length} kept on land (1..5), ${commercial} commercial (4..5), ${kib} KiB in ${seconds}s`,
  );
  return {
    file,
    format: LANDUSE_FORMAT,
    count: points.length,
    bytes: bytes.length,
    sha256: createHash("sha256").update(bytes).digest("hex"),
  };
}

if (import.meta.main) {
  const cityId = process.argv[2] ?? "nyc";
  await ingestLandUse(cityId, await loadLandContext(cityId));
}
