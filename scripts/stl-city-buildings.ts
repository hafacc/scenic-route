// The City of St. Louis's footprints, each with a roof height in feet; no license is stated.

import { cached } from "./cache";
import type { HeightedBuilding } from "./geometry";
import { fetchJson } from "./http";
import { buildLandTest } from "./land-filter";
import type { Polygon } from "./overpass";
import { fetchStlLand } from "./stl";

// The city's BASEMAP buildings layer, which carries each building's height.
export const STL_BUILDINGS_URL =
  "https://maps9.stlouis-mo.gov/arcgis/rest/services/BASEMAP/MapServer/3";
const PAGE_SIZE = 2_000;
const REQUEST_TIMEOUT_MS = 120_000;
const MAX_ATTEMPTS = 4;
// Fails a truncated read; the layer holds 101,000 rows (2026-11-26).
const CITY_BUILDING_FLOOR = 100_000;
const FEET_TO_METERS = 0.3048;
// Under a garden shed, or over One Metropolitan Square (181 m), is a typo.
const MIN_HEIGHT_METERS = 2;
const MAX_HEIGHT_METERS = 200;

type Ring = [number, number][];

interface CityBuildingFeature {
  id?: number;
  geometry?:
    | { type: "Polygon"; coordinates: Ring[] }
    | { type: "MultiPolygon"; coordinates: Ring[][] }
    | null;
  properties?: {
    OBJECTID?: number;
    BLDGHEIGHT?: number | null;
    BASEELEV?: number | null;
    Demo_Date?: number | null;
  } | null;
}

interface FeatureCollection {
  features?: CityBuildingFeature[];
  error?: { code: number; message: string };
}

// Keyed on the last id rather than an offset, so each page's cache entry names its own rows.
function pageUrl(after: number): string {
  const url = new URL(`${STL_BUILDINGS_URL}/query`);
  url.searchParams.set("where", `OBJECTID > ${after}`);
  url.searchParams.set("outFields", "OBJECTID,BLDGHEIGHT,BASEELEV,Demo_Date");
  url.searchParams.set("orderByFields", "OBJECTID");
  url.searchParams.set("resultRecordCount", String(PAGE_SIZE));
  url.searchParams.set("returnGeometry", "true");
  url.searchParams.set("outSR", "4326");
  url.searchParams.set("f", "geojson");
  return url.toString();
}

async function fetchCityRows(): Promise<CityBuildingFeature[]> {
  const rows: CityBuildingFeature[] = [];
  let after = 0;
  for (;;) {
    const url = pageUrl(after);
    const page = await cached(
      `stl-city-buildings-${after}`,
      url,
      async () => {
        const answer = await fetchJson<FeatureCollection>(url, {
          attempts: MAX_ATTEMPTS,
          timeoutMs: REQUEST_TIMEOUT_MS,
        });
        if (answer.error || !Array.isArray(answer.features)) {
          throw new Error(
            `${STL_BUILDINGS_URL}: ${answer.error?.message ?? "no features"}`,
          );
        }
        return answer.features;
      },
      { quiet: true },
    );
    rows.push(...page);
    const last = page.at(-1)?.properties?.OBJECTID;
    if (page.length < PAGE_SIZE || last === undefined) {
      break;
    }
    after = last;
  }
  if (rows.length < CITY_BUILDING_FLOOR) {
    throw new Error(
      `${STL_BUILDINGS_URL} answered ${rows.length} rows, too few to be the whole of it (floor ${CITY_BUILDING_FLOOR})`,
    );
  }
  return rows;
}

function partsOf(geometry: CityBuildingFeature["geometry"]): Polygon[] {
  const parts =
    geometry?.type === "Polygon"
      ? [geometry.coordinates]
      : geometry?.type === "MultiPolygon"
        ? geometry.coordinates
        : [];
  return parts.map((rings) =>
    rings.map((ring) => ring.map(([lng, lat]) => ({ lat, lng }))),
  );
}

// `BLDGHEIGHT` is feet above ground and `BASEELEV` feet above sea level. The land is the build's own,
// so the list comes back in the order `tiler ndsm` measured it in.
export async function fetchStlCityBuildings(): Promise<HeightedBuilding[]> {
  const onLand = buildLandTest(await fetchStlLand());
  const rows = await fetchCityRows();
  const tally = {
    unmeasured: 0,
    implausible: 0,
    demolished: 0,
    duplicate: 0,
    offLand: 0,
  };
  // Some footprints are listed twice under two ids.
  const seen = new Set<string>();
  const buildings: HeightedBuilding[] = [];
  for (const row of rows) {
    const properties = row.properties ?? {};
    const feet = properties.BLDGHEIGHT ?? 0;
    const heightMeters = feet * FEET_TO_METERS;
    if (!(feet > 0)) {
      tally.unmeasured += 1;
      continue;
    } else if (
      heightMeters < MIN_HEIGHT_METERS ||
      heightMeters > MAX_HEIGHT_METERS
    ) {
      tally.implausible += 1;
      continue;
    } else if (properties.Demo_Date != null) {
      tally.demolished += 1;
      continue;
    }
    const key = JSON.stringify(row.geometry?.coordinates);
    if (seen.has(key)) {
      tally.duplicate += 1;
      continue;
    }
    seen.add(key);
    const base = properties.BASEELEV ?? 0;
    const baseElevationMeters = base > 0 ? base * FEET_TO_METERS : 0;
    const parts = partsOf(row.geometry).filter(
      (polygon) => (polygon[0]?.length ?? 0) >= 4,
    );
    // Any vertex on land, so a riverfront building poking past the bank is kept.
    if (!parts.some((polygon) => polygon[0].some(onLand))) {
      tally.offLand += 1;
      continue;
    }
    for (const polygon of parts) {
      buildings.push({ polygon, heightMeters, baseElevationMeters });
    }
  }
  console.error(
    `st. louis city: ${buildings.length} footprints from ${rows.length} rows — dropped ${tally.unmeasured} with no height, ${tally.implausible} under ${MIN_HEIGHT_METERS} m or over ${MAX_HEIGHT_METERS} m, ${tally.demolished} demolished, ${tally.duplicate} listed twice, ${tally.offLand} off land`,
  );
  return buildings;
}
