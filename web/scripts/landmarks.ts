import { createHash } from "node:crypto";
import { mkdir } from "node:fs/promises";
import { join } from "node:path";
import { fetchEastBayLandmarks } from "./alameda";
import { writeAtomic } from "./cache";
import { encodePoints, type NamedPoint } from "./geometry";
import { type LandContext, loadLandContext } from "./land";
import type { SourceFile } from "./manifest";
import { DATA_DIR } from "./paths";
import { fetchPhlLandmarks } from "./phl-heritage";
import { fetchSfLandmarks } from "./sf";
import type { Coord } from "./socrata";
import { NYC_OPEN_DATA } from "./socrata";
import { fetchStlLandmarks } from "./stl-heritage";

const LANDMARK_DIR = join(DATA_DIR, "landmarks");
const LANDMARK_MAGIC = "LMRK";
const LANDMARK_FORMAT = 1;
const LANDMARK_DATASET = "buis-pvji"; // LPC Individual Landmark Sites
const LANDMARK_COUNT = 1_400; // a floor; ~1,532 designated sites at the last refresh

// Latitude/longitude are WGS84; the_geom is state-plane feet and unread.
interface LandmarkRow {
  latitude?: string;
  longitude?: string;
  lpc_name?: string;
}

function toPoints(
  rows: LandmarkRow[],
  onLand: (coord: Coord) => boolean,
): NamedPoint[] {
  const points: NamedPoint[] = [];
  for (const row of rows) {
    const lat = Number.parseFloat(row.latitude ?? "");
    const lng = Number.parseFloat(row.longitude ?? "");
    if (!Number.isFinite(lat) || !Number.isFinite(lng)) {
      continue;
    }
    const point = { lat, lng, name: (row.lpc_name ?? "").trim() };
    if (onLand(point)) {
      points.push(point);
    }
  }
  return points;
}

async function nycLandmarks(land: LandContext): Promise<NamedPoint[]> {
  // `*` so reading a new column needs no refetch; the disk cache keys on the query.
  const rows = await NYC_OPEN_DATA.dataset<LandmarkRow>(
    LANDMARK_DATASET,
    { $select: "*" },
    LANDMARK_COUNT,
  );
  return toPoints(rows, land.onLand);
}

export type LandmarkSource = (land: LandContext) => Promise<NamedPoint[]>;

export const NYC_LANDMARKS: LandmarkSource = nycLandmarks;
// SF's Article 10 list; East Bay state/federal designations, as its local registers aren't data.
export const SF_LANDMARKS: LandmarkSource = async (land) => {
  const [city, eastBay] = await Promise.all([
    fetchSfLandmarks(land.onLand),
    fetchEastBayLandmarks(land),
  ]);
  return [...city, ...eastBay];
};
// The city's and county's registers, and the National Register for East St. Louis.
export const STL_LANDMARKS: LandmarkSource = fetchStlLandmarks;
// The National Register, since the city's own names addresses only.
export const PHL_LANDMARKS: LandmarkSource = fetchPhlLandmarks;

export async function ingestLandmarks(
  cityId: string,
  source: LandmarkSource | null,
  land: LandContext,
): Promise<SourceFile> {
  const started = performance.now();
  await mkdir(LANDMARK_DIR, { recursive: true });
  const points = source ? await source(land) : [];
  const bytes = encodePoints(LANDMARK_MAGIC, LANDMARK_FORMAT, points);
  const file = `${cityId}.bin`;
  await writeAtomic(join(LANDMARK_DIR, file), bytes);

  const seconds = ((performance.now() - started) / 1000).toFixed(1);
  const kib = (bytes.length / 1024).toFixed(1);
  console.error(
    `landmarks: ${points.length} on land, ${kib} KiB in ${seconds}s`,
  );
  return {
    file,
    format: LANDMARK_FORMAT,
    count: points.length,
    bytes: bytes.length,
    sha256: createHash("sha256").update(bytes).digest("hex"),
  };
}

const LANDMARKS_BY_CITY: Record<string, LandmarkSource | null> = {
  nyc: NYC_LANDMARKS,
  sf: SF_LANDMARKS,
  stl: STL_LANDMARKS,
  phl: PHL_LANDMARKS,
};

if (import.meta.main) {
  const cityId = process.argv[2] ?? "nyc";
  if (!(cityId in LANDMARKS_BY_CITY)) {
    throw new Error(`no landmark source for ${cityId}`);
  }
  await ingestLandmarks(
    cityId,
    LANDMARKS_BY_CITY[cityId],
    await loadLandContext(cityId),
  );
}
