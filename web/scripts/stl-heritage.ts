// St. Louis landmarks and murals: the city's and the county's registers, and the National Register in East St. Louis.

import { fetchFeatures } from "./arcgis";
import { cached } from "./cache";
import { haversineMeters, type NamedPoint } from "./geometry";
import type { LandContext } from "./land";

const MAX_ATTEMPTS = 4;

const CITY_SITES_SERVICE =
  "https://maps8.stlouis-mo.gov/arcgis/rest/services/PDA/Historic_Landmarks/FeatureServer/3/query";
const COUNTY_LANDMARKS_SERVICE =
  "https://services2.arcgis.com/w657bnjzrjguNyOy/arcgis/rest/services/County_Landmarks/FeatureServer/0/query";
/** The National Register's points, nationwide. */
export const NATIONAL_REGISTER_SERVICE =
  "https://services2.arcgis.com/FiaPA4ga0iQKduv3/arcgis/rest/services/nrhp_points_v1/FeatureServer/0/query";
const MURALS_SERVICE =
  "https://maps8.stlouis-mo.gov/arcgis/rest/services/CDA/RAC_Murals/MapServer/14/query";

// The register spells the city both ways; Status also carries "Removed" for delisted sites.
const EAST_ST_LOUIS_WHERE =
  "State='ILLINOIS' AND City IN ('East St. Louis','East Saint Louis') AND Status='Listed'";

// Floors that fail a truncated read: 512, 238, 5 and 28 rows on 2026-11-26.
const CITY_SITE_FLOOR = 480;
const COUNTY_LANDMARK_FLOOR = 220;
const EAST_ST_LOUIS_FLOOR = 4;
const MURAL_FLOOR = 25;

// National landmarks first, then the city's own: on a duplicate the first source's name is kept.
const CITY_SITE_ORDER: readonly string[] = ["NLM_SITE", "CLM_SITE", "NR_SITE"];

// One building listed under two designations, or twice: the shorter name's distinctive words all in the longer.
const SAME_SITE_METERS = 40;
const GENERIC_WORDS: ReadonlySet<string> = new Set([
  "aka",
  "and",
  "at",
  "bldg",
  "building",
  "buildings",
  "co",
  "company",
  "formerly",
  "house",
  "of",
  "old",
  "saint",
  "st",
  "the",
]);

interface PointFeature<Properties> {
  geometry?: { type: string; coordinates: [number, number] } | null;
  properties?: Properties | null;
}

/** Read a one-page point layer, failing a truncated read. */
export async function fetchPoints<Properties>(
  cacheName: string,
  service: string,
  where: string,
  outFields: string,
  floor: number,
): Promise<PointFeature<Properties>[]> {
  const url = new URL(service);
  url.searchParams.set("where", where);
  url.searchParams.set("outFields", outFields);
  url.searchParams.set("returnGeometry", "true");
  url.searchParams.set("outSR", "4326");
  url.searchParams.set("f", "geojson");
  const features = await cached(cacheName, url.toString(), () =>
    fetchFeatures<PointFeature<Properties>>(url.toString(), {
      attempts: MAX_ATTEMPTS,
    }),
  );
  if (features.length < floor) {
    throw new Error(
      `${service} answered ${features.length} rows, too few to be the whole of it (floor ${floor})`,
    );
  }
  return features;
}

/** A feature's point under a tidied name, or null without a geometry. */
export function pointOf(
  feature: PointFeature<unknown>,
  name: string,
): NamedPoint | null {
  const [lng, lat] = feature.geometry?.coordinates ?? [];
  if (typeof lat === "number" && typeof lng === "number") {
    return { lat, lng, name: name.replace(/\s+/g, " ").trim() };
  } else {
    return null;
  }
}

function wordsOf(name: string): Set<string> {
  const words = name
    .toLowerCase()
    .replace(/[’']s\b/g, "")
    .split(/[^a-z]+/)
    .filter((word) => word.length >= 2 && !GENERIC_WORDS.has(word));
  return new Set(words);
}

/** Whether two register points are the same site, by distance and the words their names share. */
export function sameSite(left: NamedPoint, right: NamedPoint): boolean {
  const meters = haversineMeters(left, right);
  if (meters > SAME_SITE_METERS) {
    return false;
  }
  const leftWords = wordsOf(left.name ?? "");
  const rightWords = wordsOf(right.name ?? "");
  const [fewer, more] =
    leftWords.size <= rightWords.size
      ? [leftWords, rightWords]
      : [rightWords, leftWords];
  return fewer.size > 0 && [...fewer].every((word) => more.has(word));
}

/** Add the points naming no site already kept, and count them; a few hundred, so by direct scan. */
export function withoutDuplicates(
  points: readonly NamedPoint[],
  kept: NamedPoint[],
): number {
  let added = 0;
  for (const point of points) {
    if (!kept.some((earlier) => sameSite(earlier, point))) {
      kept.push(point);
      added += 1;
    }
  }
  return added;
}

/** Fetch the region's designated landmarks, deduplicated across registers and clipped to land. */
export async function fetchStlLandmarks(
  land: LandContext,
): Promise<NamedPoint[]> {
  const [citySites, countyLandmarks, eastStLouis] = await Promise.all([
    fetchPoints<{ SITE_TYPE?: string; SITE_NAME?: string }>(
      "stl-city-historic-sites",
      CITY_SITES_SERVICE,
      "1=1",
      "OBJECTID,SITE_TYPE,SITE_NAME",
      CITY_SITE_FLOOR,
    ),
    fetchPoints<{ Name?: string; Demolished?: string }>(
      "stl-county-landmarks",
      COUNTY_LANDMARKS_SERVICE,
      "1=1",
      "OBJECTID,Name,Demolished",
      COUNTY_LANDMARK_FLOOR,
    ),
    fetchPoints<{ RESNAME?: string }>(
      "nrhp-east-st-louis",
      NATIONAL_REGISTER_SERVICE,
      EAST_ST_LOUIS_WHERE,
      "OBJECTID,RESNAME",
      EAST_ST_LOUIS_FLOOR,
    ),
  ]);

  const rank = (type: string | undefined): number => {
    const at = CITY_SITE_ORDER.indexOf(type ?? "");
    return at === -1 ? CITY_SITE_ORDER.length : at;
  };
  const city = [...citySites]
    .sort(
      (left, right) =>
        rank(left.properties?.SITE_TYPE) - rank(right.properties?.SITE_TYPE),
    )
    .map((feature) => pointOf(feature, feature.properties?.SITE_NAME ?? ""));
  const county = countyLandmarks
    .filter((feature) => feature.properties?.Demolished !== "Yes")
    .map((feature) => pointOf(feature, feature.properties?.Name ?? ""));
  const illinois = eastStLouis.map((feature) =>
    pointOf(feature, feature.properties?.RESNAME ?? ""),
  );

  const onLand = (points: (NamedPoint | null)[]): NamedPoint[] =>
    points.filter(
      (point): point is NamedPoint => point !== null && land.onLand(point),
    );
  const kept: NamedPoint[] = [];
  const tallies = [
    ["city", city],
    ["county", county],
    ["East St. Louis", illinois],
  ] as const;
  const lines = tallies.map(([source, points]) => {
    const landed = onLand(points);
    const added = withoutDuplicates(landed, kept);
    return `${source} ${added} kept of ${points.length} (${points.length - landed.length} off land, ${landed.length - added} duplicates)`;
  });
  console.error(
    `  stl landmarks: ${lines.join("; ")}; ${countyLandmarks.length - county.length} county rows demolished`,
  );
  return kept;
}

/** Fetch the Regional Arts Commission's city murals on land. */
export async function fetchStlMurals(land: LandContext): Promise<NamedPoint[]> {
  const features = await fetchPoints<{
    USER_Title?: string;
    USER_Artist?: string;
  }>(
    "stl-city-murals",
    MURALS_SERVICE,
    "1=1",
    "OBJECTID,USER_Title,USER_Artist",
    MURAL_FLOOR,
  );
  const murals: NamedPoint[] = [];
  for (const feature of features) {
    const title = (feature.properties?.USER_Title ?? "").trim();
    const artist = (feature.properties?.USER_Artist ?? "").trim();
    const untitled = title === "" || title.toLowerCase() === "untitled";
    const name = untitled && artist !== "" ? `Mural by ${artist}` : title;
    const point = pointOf(feature, name);
    if (point !== null && land.onLand(point)) {
      murals.push(point);
    }
  }
  console.error(`  stl murals: ${murals.length} of ${features.length} on land`);
  return murals;
}
