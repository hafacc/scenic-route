// Philadelphia's land: the city, Upper Darby with the two boroughs it surrounds or adjoins, and Camden
// across the Delaware; and the ArcGIS reader every source of theirs shares.

import {
  envelopeQuery,
  featureCount,
  fetchFeatures,
  type KeysetQuery,
  keysetPages,
} from "./arcgis";
import { cached } from "./cache";
import { buildLandTest } from "./land-filter";
import type { Bounds } from "./manifest";
import type { Polygon } from "./overpass";
import type { Coord } from "./socrata";
import {
  boxOfRings,
  fetchRivers,
  type GeoJsonFeature,
  geoJsonQuery,
  polygonsOf,
  type Ring,
  ringAreaSquareMeters,
  toPolygons,
} from "./stl";

// The city's ArcGIS organization, which every city layer here is in.
export const PHL_SERVICES =
  "https://services.arcgis.com/fLeGjb7u4uXqeF9q/arcgis/rest/services";

const REQUEST_TIMEOUT_MS = 180_000;
const MAX_ATTEMPTS = 5;
const METERS_PER_DEGREE = 111_320;
const PAGE_SIZE = 2_000; // the layers' maxRecordCount

/** One read of an ArcGIS layer. */
export interface LayerRead {
  cacheName: string;
  service: string; // the layer, without /query
  where: string;
  outFields: string;
  floor: number; // fails a truncated read
  pageSize?: number;
  geometryPrecision?: number;
  maxAllowableOffset?: number; // degrees
  box?: Bounds; // narrows the read to rows whose box meets this one
}

/** Read a layer page by page, keyed by object id, checked against the server's own count. */
export async function* phlPages<Properties>({
  cacheName,
  service,
  where,
  outFields,
  floor,
  pageSize = PAGE_SIZE,
  geometryPrecision,
  maxAllowableOffset,
  box,
}: LayerRead): AsyncGenerator<GeoJsonFeature<Properties>[]> {
  const pageUrl = (after: number): string => {
    const url = geoJsonQuery(
      `${service}/query`,
      `(${where}) AND OBJECTID > ${after}`,
      outFields,
    );
    url.searchParams.set("orderByFields", "OBJECTID");
    if (box !== undefined) {
      envelopeQuery(url, box);
    }
    url.searchParams.set("resultRecordCount", String(pageSize));
    if (geometryPrecision !== undefined) {
      url.searchParams.set("geometryPrecision", String(geometryPrecision));
    }
    if (maxAllowableOffset !== undefined) {
      url.searchParams.set("maxAllowableOffset", String(maxAllowableOffset));
    }
    return url.toString();
  };
  const query: KeysetQuery<GeoJsonFeature<Properties>> = {
    pageUrl,
    idOf: (feature) => feature.id,
    cacheName,
    timeoutMs: REQUEST_TIMEOUT_MS,
    attempts: MAX_ATTEMPTS,
  };
  let rows = 0;
  for await (const page of keysetPages(query)) {
    rows += page.length;
    yield page;
  }
  const count = await featureCount(pageUrl(0), cacheName, {
    timeoutMs: REQUEST_TIMEOUT_MS,
    attempts: MAX_ATTEMPTS,
  });
  if (rows !== count || rows < floor) {
    throw new Error(
      `${service} answered ${rows} rows where it counts ${count} (floor ${floor})`,
    );
  }
}

/** Read a whole layer. */
export async function phlLayer<Properties>(
  read: LayerRead,
): Promise<GeoJsonFeature<Properties>[]> {
  const features: GeoJsonFeature<Properties>[] = [];
  for await (const page of phlPages<Properties>(read)) {
    features.push(...page);
  }
  return features;
}

const CITY_LIMITS_SERVICE = `${PHL_SERVICES}/City_Limits/FeatureServer/0/query`;
const TIGER_SERVICE =
  "https://tigerweb.geo.census.gov/arcgis/rest/services/TIGERweb/Places_CouSub_ConCity_SubMCD/MapServer";
const COUNTY_SUBDIVISION_LAYER = 1;
const PLACE_LAYER = 4;
// Upper Darby township, Millbourne, and East Lansdowne, which the township surrounds.
const UPPER_DARBY_GEOIDS: readonly string[] = [
  "4204579000",
  "4204549504",
  "4204521384",
];
const CAMDEN_GEOID = "3410000";
// Slivers the river cut leaves at bridges and on the mid-channel boundary.
const MIN_LAND_PIECE_SQUARE_METERS = 1_000;
// Upper Darby's smaller piece, 0.87 km², touches neither the rest of it nor the city.
const MAX_DROPPED_SQUARE_METERS = 1_000_000;
// The tiler reads land on a 20 m grid, which leaves a creek narrower than a cell's diagonal as a
// dashed line of holes in the canopy that meets over it.
const MIN_RIVER_METERS = 28;
// The city and TIGER draw their shared line a few meters apart, which leaves hairline gaps along it.
const MAX_SEAM_SQUARE_METERS = 5_000;

/** The region's land, and what each part's sources are asked for. */
export interface PhlLand {
  land: Polygon[];
  city: Polygon[]; // the city's share, exactly as it was before the others joined it
  added: Polygon[]; // the rest's
  // The legal lines, rivers and all.
  upperDarby: Polygon[];
  camden: Polygon[];
}

function squareMetersOf(polygons: readonly Ring[][]): number {
  return polygons.reduce(
    (sum, [outer, ...holes]) =>
      sum +
      ringAreaSquareMeters(outer) -
      holes.reduce((hole, ring) => hole + ringAreaSquareMeters(ring), 0),
    0,
  );
}

const largeEnough = ([outer]: Ring[]): boolean =>
  ringAreaSquareMeters(outer) >= MIN_LAND_PIECE_SQUARE_METERS;

async function fetchCityLimits(): Promise<Ring[][]> {
  const url = geoJsonQuery(CITY_LIMITS_SERVICE, "1=1", "OBJECTID").toString();
  const features = await cached("phl-city-limits", url, () =>
    fetchFeatures<GeoJsonFeature<unknown>>(url, { attempts: MAX_ATTEMPTS }),
  );
  const city = features.flatMap((feature) => polygonsOf(feature.geometry));
  if (city.length === 0) {
    throw new Error("the city limits layer answered no polygon");
  }
  return city;
}

async function fetchTiger(
  name: string,
  layer: number,
  geoids: readonly string[],
): Promise<Ring[][]> {
  const where = `GEOID IN (${geoids.map((geoid) => `'${geoid}'`).join(",")})`;
  const url = geoJsonQuery(
    `${TIGER_SERVICE}/${layer}/query`,
    where,
    "GEOID,NAME",
  ).toString();
  const features = await cached(`tigerweb-${name}`, url, () =>
    fetchFeatures<GeoJsonFeature<unknown>>(url, { attempts: MAX_ATTEMPTS }),
  );
  if (features.length !== geoids.length) {
    throw new Error(
      `TIGERweb has ${features.length} of the ${geoids.length} outlines of ${name}`,
    );
  }
  return features.flatMap((feature) => polygonsOf(feature.geometry));
}

// A long shape's mean width: twice its area over its outline.
function meanWidthMeters([outer]: Ring[]): number {
  const eastward = Math.cos((outer[0][1] * Math.PI) / 180);
  let around = 0;
  for (let at = 1; at < outer.length; at++) {
    around += Math.hypot(
      (outer[at][0] - outer[at - 1][0]) * eastward,
      outer[at][1] - outer[at - 1][1],
    );
  }
  return (2 * ringAreaSquareMeters(outer)) / (around * METERS_PER_DEGREE);
}

async function fetchWideRivers(
  ground: Ring[][],
  place: string,
): Promise<Ring[][]> {
  const rivers = await fetchRivers(boxOfRings(ground), place);
  return rivers.filter((river) => meanWidthMeters(river) >= MIN_RIVER_METERS);
}

// The legal lines run mid-river, so the Delaware, the Schuylkill and the wider creeks are cut out.
async function buildPhlLand(): Promise<PhlLand> {
  const { union, difference } = await import("polygon-clipping");
  type Geometry = Parameters<typeof union>[0];
  const [city, townships, camden] = await Promise.all([
    fetchCityLimits(),
    fetchTiger("upper-darby", COUNTY_SUBDIVISION_LAYER, UPPER_DARBY_GEOIDS),
    fetchTiger("camden", PLACE_LAYER, [CAMDEN_GEOID]),
  ]);
  const [largest, ...rest] = (
    union(
      ...(townships.map((polygon) => [polygon]) as [Geometry, ...Geometry[]]),
    ) as Ring[][]
  ).sort(
    ([left], [right]) =>
      ringAreaSquareMeters(right) - ringAreaSquareMeters(left),
  );
  const dropped = squareMetersOf(rest);
  if (dropped > MAX_DROPPED_SQUARE_METERS) {
    throw new Error(
      `Upper Darby's detached pieces have grown to ${(dropped / 1e6).toFixed(2)} km²`,
    );
  }
  const upperDarby: Ring[][] = [[largest[0]]];

  const joined = union(
    city as Geometry,
    upperDarby as Geometry,
    camden as Geometry,
  ) as Ring[][];
  for (const [, ...seams] of joined) {
    for (const seam of seams) {
      if (ringAreaSquareMeters(seam) > MAX_SEAM_SQUARE_METERS) {
        throw new Error(
          `the outlines leave a ${ringAreaSquareMeters(seam).toFixed(0)} m² hole between them`,
        );
      }
    }
  }
  const ground = joined.map(([outer]): Ring[] => [outer]);
  const [cityRivers, rivers] = await Promise.all([
    fetchWideRivers(city, "phl"),
    fetchWideRivers(ground, "phl-region"),
  ]);
  const cut = (from: Ring[][], ...holes: Ring[][][]): Ring[][] =>
    (difference(from as Geometry, ...(holes as Geometry[])) as Ring[][]).filter(
      largeEnough,
    );
  const land = cut(ground, rivers);
  const cityLand = cut(city, cityRivers);
  // From the filled ground, so the gaps along the shared line belong to a part too.
  const added = cut(ground, city, rivers);
  const squareKm = (polygons: readonly Ring[][]): string =>
    (squareMetersOf(polygons) / 1e6).toFixed(1);
  console.error(
    `  phl land: ${land.length} polygons, ${squareKm(land)} km²: the city's ${squareKm(cityLand)} km²` +
      ` and ${squareKm(added)} km² of Upper Darby and Camden, less ${rivers.length} river polygons` +
      ` (${(dropped / 1e6).toFixed(2)} km² of Upper Darby stands apart and is dropped)`,
  );
  return {
    land: toPolygons(land),
    city: toPolygons(cityLand),
    added: toPolygons(added),
    upperDarby: toPolygons(upperDarby),
    camden: toPolygons(camden),
  };
}

// Memoized: the land, the canopy, the streets, the buildings and the elevation all ask for it.
let phlLand: Promise<PhlLand> | null = null;

/** The region's land and the outlines that split it among its sources. */
export function fetchPhlOutlines(): Promise<PhlLand> {
  phlLand ??= buildPhlLand();
  return phlLand;
}

/** The region's land, less the rivers. */
export async function fetchPhlLand(): Promise<Polygon[]> {
  return (await fetchPhlOutlines()).land;
}

/** Whether a point is in one of the added areas' legal lines and outside the city's land. */
export async function insideAdded(
  area: "upperDarby" | "camden",
): Promise<(coord: Coord) => boolean> {
  const outlines = await fetchPhlOutlines();
  const inArea = buildLandTest(outlines[area]);
  const inCity = buildLandTest(outlines.city);
  return (coord) => inArea(coord) && !inCity(coord);
}
