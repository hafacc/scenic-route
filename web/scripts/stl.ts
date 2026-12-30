// St. Louis: the city, the central corridor of the county, and East St. Louis across the river.
// Neither the city nor the county states a license for its layers; both are credited in About.

import { createHash } from "node:crypto";
import { access, mkdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import { fromFile } from "geotiff";
import { landCutter } from "./alcc";
import {
  allFeatures,
  envelopeQuery,
  featureCount,
  fetchFeatures,
} from "./arcgis";
import {
  CACHE_DIR,
  cached,
  cachedFile,
  readEntry,
  writeAtomic,
  writeEntry,
} from "./cache";
import {
  encodeFloatTiff,
  forwardTmerc,
  type Grid,
  inverseTmerc,
  polygonsOfMask,
  ringToCoords,
  type Tmerc,
  UTM_15N,
} from "./canopy-raster";
import { boxOf, densify } from "./geometry";
import { unzip } from "./gtfs";
import { fetchBytes } from "./http";
import type { LandContext } from "./land";
import { buildLandTest } from "./land-filter";
import type { Polygon } from "./overpass";
import { projectX, projectY } from "./planar";
import {
  halfOffsetMeters,
  type SidedSegment,
  type SideState,
  type Survey,
  stations,
} from "./sidewalks";
import type { Coord, Tree } from "./socrata";
import {
  genusOfCommonName,
  genusOfLatinName,
  isStandingTree,
} from "./stl-genus";
import {
  FLAG_STRUCTURE,
  ROAD_ALLEY,
  ROAD_BRIDGE,
  ROAD_STREET,
  type RoadType,
  type Segment,
} from "./streets";

// The tree register's credit line.
export const STL_TREE_ATTRIBUTION =
  "City of St. Louis Forestry Division street and park trees";
// The tree register's page.
export const STL_TREE_SOURCE_URL =
  "https://www.stlouis-mo.gov/data/datasets/dataset.cfm?id=127";
// The street layers' credit line.
export const STL_STREET_ATTRIBUTION =
  "City of St. Louis streets, St. Louis County street centerlines, and IDOT functional class roads";
// The city's street layer.
export const STL_STREET_SOURCE_URL =
  "https://maps9.stlouis-mo.gov/arcgis/rest/services/BASEMAP/MapServer/0";
// The land cover's credit line.
export const STL_CANOPY_ATTRIBUTION =
  "Tree cover © US EPA EnviroAtlas (St. Louis 1 m land cover)";
// The land cover's fact sheet.
export const STL_CANOPY_SOURCE_URL =
  "https://enviroatlas.epa.gov/enviroatlas/datafactsheets/fct_meter_scale_urban_land_cover.pdf";
// The canopy height model's credit line.
export const STL_HEIGHT_ATTRIBUTION =
  "Canopy heights © Meta and World Resources Institute (CC BY 4.0)";
// The canopy height model's registry page.
export const STL_HEIGHT_SOURCE_URL =
  "https://registry.opendata.aws/dataforgood-fb-forests/";

const REQUEST_TIMEOUT_MS = 120_000;
const MAX_ATTEMPTS = 4;
const PAGE_SIZE = 2_000;
const DENSIFY_METERS = 25;
const DROP_LENGTH_METERS = 0.5;
const UNNAMED_ID = 0xffff;
const METERS_PER_DEGREE_LAT = 111_320;

const CITY_LIMITS_SERVICE =
  "https://maps8.stlouis-mo.gov/arcgis/rest/services/STLOUIS/BOUNDARIES/MapServer/8/query";
const COUNTY_SERVICES =
  "https://maps.stlouisco.com/hosting/rest/services/OpenData/OpenData/FeatureServer";
const PLACES_SERVICE =
  "https://tigerweb.geo.census.gov/arcgis/rest/services/TIGERweb/Places_CouSub_ConCity_SubMCD/MapServer/4/query";
const EAST_ST_LOUIS_GEOID = "1722255";
// MTFCC H3010 is stream/river: the Mississippi, the Meramec and the River Des Peres channel.
const HYDRO_SERVICE =
  "https://tigerweb.geo.census.gov/arcgis/rest/services/TIGERweb/Hydro/MapServer/1/query";
const RIVER_CODES = "('H3010')";
const WATER_MARGIN_DEGREES = 0.1;

// The county's corridor: municipalities centered in this band of latitude and east of this meridian.
const CORRIDOR_SOUTH = 38.56;
const CORRIDOR_NORTH = 38.69;
const CORRIDOR_WEST = -90.43;
const UNINCORPORATED = "UNINCORPORATED";
// Pockets on the corridor's north edge, between it and the city, that the band and the enclosure miss.
const CORRIDOR_ADDITIONS: ReadonlySet<string> = new Set([
  "BEVERLY HILLS",
  "UPLANDS PARK",
  "VELDA CITY",
  "VELDA VILLAGE HILLS",
]);
// Fails a truncated read; the county lists 126 pieces (2026-11-26).
const COUNTY_PIECE_FLOOR = 120;
// Slivers the river cut leaves at bridge abutments and on the mid-channel boundary.
const MIN_LAND_PIECE_SQUARE_METERS = 1_000;

// polygon-clipping's closed ring of [lng, lat] pairs.
export type Ring = [number, number][];

export type GeoJsonGeometry =
  | { type: "Polygon"; coordinates: Ring[] }
  | { type: "MultiPolygon"; coordinates: Ring[][] }
  | { type: "LineString"; coordinates: [number, number][] }
  | { type: "MultiLineString"; coordinates: [number, number][][] }
  | { type: "Point"; coordinates: [number, number] };

export interface GeoJsonFeature<Properties> {
  id?: number;
  geometry?: GeoJsonGeometry | null;
  properties?: Properties | null;
}

export function polygonsOf(
  geometry: GeoJsonGeometry | null | undefined,
): Ring[][] {
  if (geometry?.type === "Polygon") {
    return [geometry.coordinates];
  } else if (geometry?.type === "MultiPolygon") {
    return geometry.coordinates;
  } else {
    return [];
  }
}

export function lineStringsOf(
  geometry: GeoJsonGeometry | null | undefined,
): [number, number][][] {
  if (geometry?.type === "LineString") {
    return [geometry.coordinates];
  } else if (geometry?.type === "MultiLineString") {
    return geometry.coordinates;
  } else {
    return [];
  }
}

export function toPolygons(multi: Ring[][]): Polygon[] {
  return multi.map((polygon) =>
    polygon.map((ring) => ring.map(([lng, lat]) => ({ lat, lng }))),
  );
}

// Flat-earth shoelace, with longitude scaled at the ring's mean latitude.
export function ringAreaSquareMeters(ring: Ring): number {
  let doubled = 0;
  let latitude = 0;
  for (
    let index = 0, previous = ring.length - 1;
    index < ring.length;
    previous = index++
  ) {
    doubled +=
      ring[previous][0] * ring[index][1] - ring[index][0] * ring[previous][1];
    latitude += ring[index][1];
  }
  latitude /= Math.max(ring.length, 1);
  return (
    (Math.abs(doubled) / 2) *
    METERS_PER_DEGREE_LAT *
    METERS_PER_DEGREE_LAT *
    Math.cos((latitude * Math.PI) / 180)
  );
}

// Area-weighted over the outer rings, in degrees.
function centroidOf(polygons: readonly Ring[][]): Coord {
  let area = 0;
  let lng = 0;
  let lat = 0;
  for (const [outer] of polygons) {
    for (let index = 0; index + 1 < outer.length; index++) {
      const [fromLng, fromLat] = outer[index];
      const [toLng, toLat] = outer[index + 1];
      const cross = fromLng * toLat - toLng * fromLat;
      area += cross;
      lng += (fromLng + toLng) * cross;
      lat += (fromLat + toLat) * cross;
    }
  }
  return { lat: lat / (3 * area), lng: lng / (3 * area) };
}

export function geoJsonQuery(
  service: string,
  where: string,
  outFields: string,
): URL {
  const url = new URL(service);
  url.searchParams.set("where", where);
  url.searchParams.set("outFields", outFields);
  url.searchParams.set("returnGeometry", "true");
  url.searchParams.set("outSR", "4326");
  url.searchParams.set("f", "geojson");
  return url;
}

async function fetchCityLimits(): Promise<Ring[][]> {
  const url = geoJsonQuery(CITY_LIMITS_SERVICE, "1=1", "OBJECTID");
  const features = await cached("stl-city-limits", url.toString(), () =>
    fetchFeatures<GeoJsonFeature<unknown>>(url.toString(), {
      attempts: MAX_ATTEMPTS,
    }),
  );
  const rings = features.flatMap((feature) => polygonsOf(feature.geometry));
  if (rings.length === 0) {
    throw new Error("the city's boundary layer answered no polygon");
  }
  return rings;
}

interface CountyPiece {
  name: string;
  polygons: Ring[][];
  centroid: Coord;
}

async function fetchCountyPieces(): Promise<CountyPiece[]> {
  const url = geoJsonQuery(
    `${COUNTY_SERVICES}/6/query`,
    "1=1",
    "OBJECTID,MUNICIPALITY",
  );
  url.searchParams.set("orderByFields", "OBJECTID");
  const features = await cached(
    "stl-county-municipalities",
    url.toString(),
    () =>
      fetchFeatures<GeoJsonFeature<{ MUNICIPALITY?: string }>>(url.toString(), {
        attempts: MAX_ATTEMPTS,
      }),
  );
  if (features.length < COUNTY_PIECE_FLOOR) {
    throw new Error(
      `St. Louis County answered ${features.length} municipal pieces, too few to be the whole county`,
    );
  }
  return features.map((feature) => {
    const polygons = polygonsOf(feature.geometry);
    return {
      name: (feature.properties?.MUNICIPALITY ?? "").trim().toUpperCase(),
      polygons,
      centroid: centroidOf(polygons),
    };
  });
}

async function fetchEastStLouis(): Promise<Ring[][]> {
  const url = geoJsonQuery(
    PLACES_SERVICE,
    `GEOID='${EAST_ST_LOUIS_GEOID}'`,
    "GEOID,NAME",
  );
  const features = await cached("tigerweb-east-st-louis", url.toString(), () =>
    fetchFeatures<GeoJsonFeature<unknown>>(url.toString(), {
      attempts: MAX_ATTEMPTS,
    }),
  );
  const rings = features.flatMap((feature) => polygonsOf(feature.geometry));
  if (rings.length === 0) {
    throw new Error(`TIGERweb has no place ${EAST_ST_LOUIS_GEOID}`);
  }
  return rings;
}

interface Box {
  west: number;
  south: number;
  east: number;
  north: number;
}

export function boxOfRings(multi: readonly Ring[][]): Box {
  const box: Box = {
    west: Number.POSITIVE_INFINITY,
    south: Number.POSITIVE_INFINITY,
    east: Number.NEGATIVE_INFINITY,
    north: Number.NEGATIVE_INFINITY,
  };
  for (const polygon of multi) {
    for (const [lng, lat] of polygon[0]) {
      box.west = Math.min(box.west, lng);
      box.east = Math.max(box.east, lng);
      box.south = Math.min(box.south, lat);
      box.north = Math.max(box.north, lat);
    }
  }
  return box;
}

export async function fetchRivers(box: Box, place: string): Promise<Ring[][]> {
  const url = geoJsonQuery(HYDRO_SERVICE, `MTFCC IN ${RIVER_CODES}`, "NAME");
  envelopeQuery(url, {
    west: box.west - WATER_MARGIN_DEGREES,
    south: box.south - WATER_MARGIN_DEGREES,
    east: box.east + WATER_MARGIN_DEGREES,
    north: box.north + WATER_MARGIN_DEGREES,
  });
  const features = await cached(
    `tigerweb-${place}-rivers`,
    url.toString(),
    () =>
      fetchFeatures<GeoJsonFeature<unknown>>(url.toString(), {
        attempts: MAX_ATTEMPTS,
      }),
  );
  if (features.length === 0) {
    throw new Error(`TIGERweb returned no river over ${place}`);
  }
  return features.flatMap((feature) => polygonsOf(feature.geometry));
}

interface StlLand {
  land: Polygon[];
  city: Polygon[];
  eastStLouis: Polygon[]; // the legal line, river and all
}

// The city's legal line runs mid-river, so the rivers are cut out after the union.
async function buildStlLand(): Promise<StlLand> {
  const { union, difference } = await import("polygon-clipping");
  type Geometry = Parameters<typeof union>[0];
  const [city, pieces, eastStLouis] = await Promise.all([
    fetchCityLimits(),
    fetchCountyPieces(),
    fetchEastStLouis(),
  ]);
  const corridor = pieces.filter(
    ({ name, centroid }) =>
      CORRIDOR_ADDITIONS.has(name) ||
      (name !== UNINCORPORATED &&
        centroid.lat >= CORRIDOR_SOUTH &&
        centroid.lat <= CORRIDOR_NORTH &&
        centroid.lng > CORRIDOR_WEST),
  );
  const missing = [...CORRIDOR_ADDITIONS].filter(
    (name) => !pieces.some((piece) => piece.name === name),
  );
  if (missing.length > 0) {
    throw new Error(`St. Louis County lists no ${missing.join(", ")}`);
  }
  const joined = union(
    city as Geometry,
    ...corridor.map(({ polygons }) => polygons as Geometry),
  ) as Ring[][];
  // Holes are the municipalities and unincorporated pockets the corridor surrounds.
  const filled = joined.map((polygon): Ring[] => [polygon[0]]);
  const filledTest = buildLandTest(toPolygons(filled));
  const joinedTest = buildLandTest(toPolygons(joined));
  const enclosed = pieces.filter(
    (piece) =>
      !corridor.includes(piece) &&
      filledTest(piece.centroid) &&
      !joinedTest(piece.centroid),
  );
  const ground = union(filled as Geometry, eastStLouis as Geometry) as Ring[][];
  const rivers = await fetchRivers(boxOfRings(ground), "stl");
  const cut = difference(ground as Geometry, rivers as Geometry) as Ring[][];
  const kept = cut.filter(
    ([outer]) => ringAreaSquareMeters(outer) >= MIN_LAND_PIECE_SQUARE_METERS,
  );
  const names = (list: readonly CountyPiece[]): string =>
    [...new Set(list.map(({ name }) => name.toLowerCase()))].sort().join(", ");
  console.error(
    `  stl land: the city, ${corridor.length} corridor municipalities (${names(corridor)}),` +
      ` ${enclosed.length} enclosed pieces filled (${names(enclosed)}) and East St. Louis` +
      ` less ${rivers.length} river polygons = ${kept.length} land polygons` +
      ` (${cut.length - kept.length} slivers under ${MIN_LAND_PIECE_SQUARE_METERS} m² dropped)`,
  );
  return {
    land: toPolygons(kept),
    city: toPolygons(city),
    eastStLouis: toPolygons(eastStLouis),
  };
}

// Memoized: the land, the canopy cut, the county street filter and the elevation all ask for it.
let stlLand: Promise<StlLand> | null = null;

function memoizedLand(): Promise<StlLand> {
  stlLand ??= buildStlLand();
  return stlLand;
}

// The region's land: the city, the corridor and East St. Louis, less the rivers.
export async function fetchStlLand(): Promise<Polygon[]> {
  return (await memoizedLand()).land;
}

// The land and the two legal outlines that split it among the building sources.
export async function fetchStlOutlines(): Promise<StlLand> {
  return await memoizedLand();
}

interface CityStreetRow {
  OBJECTID?: number;
  StreetName?: string | null;
  RoadType?: string | null;
  WidthMin?: number | null;
  SpeedLimit?: number | null;
  Bridge?: number | null;
}

interface CountyStreetRow {
  OBJECTID?: number;
  FULL_NAME?: string | null;
}

interface StateRoadRow {
  OBJECTID?: number;
}

// Interstates, the to-be-removed rows, ramps (A61-A63) and vacated streets are out; some interstate
// segments are filed as roads, under the limited-access code A10 or by name.
const CITY_STREET_WHERE =
  "RoadType IN ('Road','Alley') AND (Vacated IS NULL OR Vacated <> 1)" +
  " AND FeatureTypeCode NOT IN ('A10','A61','A62','A63')" +
  " AND (StreetName IS NULL OR StreetName NOT LIKE 'Interstate %')";
// County SYMBOL: 1-5 and 12 are streets; 6, 7, 8, 10, 13 and 14 are highways, ramps and private ways.
const COUNTY_STREET_WHERE = "SYMBOL IN (1,2,3,4,5,12) AND STATUS='Current'";
// IDOT functional class 1 is interstate, 2 freeway or expressway.
const STATE_ROAD_WHERE = "FC NOT IN ('1','2')";
const STATE_ROAD_SERVICE =
  "https://gis1.dot.illinois.gov/arcgis/rest/services/AdministrativeData/FunctionalClass/MapServer/0";

// Distinct id spaces, each under a u32: the city's and county's OBJECTIDs both start at 1.
const COUNTY_ID_OFFSET = 100_000_000;
// Where IDOT's ids start, and so where Illinois begins.
export const STATE_ROAD_ID_OFFSET = 200_000_000;

// Floors against a truncated read, a little under the counts of 2026-11-26. The county's layer is
// read whole: with an envelope its pages come back a few rows short, which reads as the last page.
// IDOT's are full under one (7,314 rows on 2026-11-27, its count), so a boxed read is checked
// against the server's count of the box instead.
const CITY_STREET_FLOOR = 18_000;
const COUNTY_STREET_FLOOR = 72_000;
const STATE_ROAD_FLOOR = 7_000;

// `WidthMin` is right-of-way feet: the roadway is what two 12 ft sidewalk strips leave of it.
const ROW_SIDEWALK_FEET = 24;
const MIN_ROADWAY_FEET = 20;
// Narrower rights of way are recorded loosely; 0 hands the tiler its 30 ft default.
const MIN_MEASURED_ROW_FEET = 40;

// A city street's roadway feet from its right of way; 0 where the tiler should assume one.
export function cityRoadwayFeet(roadType: RoadType, rowFeet: number): number {
  if (roadType === ROAD_ALLEY) {
    return Math.min(255, Math.round(rowFeet));
  } else if (rowFeet >= MIN_MEASURED_ROW_FEET) {
    return Math.min(
      255,
      Math.round(Math.max(MIN_ROADWAY_FEET, rowFeet - ROW_SIDEWALK_FEET)),
    );
  } else {
    return 0;
  }
}

function pagedUrl(
  service: string,
  where: string,
  outFields: string,
  offset: number,
  box: Box | null,
  pageSize: number = PAGE_SIZE,
): string {
  const url = geoJsonQuery(`${service}/query`, where, outFields);
  if (box !== null) {
    envelopeQuery(url, box);
  }
  // Without an order, ArcGIS may repeat or skip rows between pages.
  url.searchParams.set("orderByFields", "OBJECTID");
  url.searchParams.set("resultOffset", String(offset));
  url.searchParams.set("resultRecordCount", String(pageSize));
  return url.toString();
}

async function fetchLayer<Properties>(
  cacheName: string,
  service: string,
  where: string,
  outFields: string,
  box: Box | null,
  floor: number,
  // At most the layer's maxRecordCount, or a cut page reads as the layer's end.
  pageSize: number = PAGE_SIZE,
): Promise<GeoJsonFeature<Properties>[]> {
  const features = await allFeatures<GeoJsonFeature<Properties>>({
    pageUrl: (offset) =>
      pagedUrl(service, where, outFields, offset, box, pageSize),
    pageSize,
    cacheName,
    timeoutMs: REQUEST_TIMEOUT_MS,
    attempts: MAX_ATTEMPTS,
  });
  if (features.length < floor) {
    throw new Error(
      `${service} answered ${features.length} rows, too few to be the whole of it (floor ${floor})`,
    );
  }
  if (box !== null) {
    const count = await featureCount(
      pagedUrl(service, where, outFields, 0, box),
      cacheName,
      { timeoutMs: REQUEST_TIMEOUT_MS, attempts: MAX_ATTEMPTS },
    );
    if (features.length !== count) {
      throw new Error(
        `${service} answered ${features.length} rows in the box, but counts ${count} there`,
      );
    }
  }
  return features;
}

export interface Tally {
  kept: number;
  offLand: number;
  degenerate: number;
}

// Kept when either end or the middle passes `keep`, so river bridges survive the water cut.
export function appendLines(
  segments: Segment[],
  geometry: GeoJsonGeometry | null | undefined,
  keep: (coord: Coord) => boolean,
  tally: Tally,
  record: Omit<Segment, "points" | "lengthMeters" | "nameId">,
): void {
  for (const part of lineStringsOf(geometry)) {
    const points: Coord[] = [];
    for (const [lng, lat] of part) {
      const previous = points[points.length - 1];
      if (!previous || previous.lng !== lng || previous.lat !== lat) {
        points.push({ lat, lng });
      }
    }
    if (points.length < 2) {
      tally.degenerate += 1;
      continue;
    }
    const middle = points[Math.floor(points.length / 2)];
    if (!keep(points[0]) && !keep(points[points.length - 1]) && !keep(middle)) {
      tally.offLand += 1;
      continue;
    }
    const dense = densify(points, DENSIFY_METERS);
    if (dense.lengthMeters < DROP_LENGTH_METERS) {
      tally.degenerate += 1;
      continue;
    }
    tally.kept += 1;
    segments.push({
      ...record,
      nameId: UNNAMED_ID,
      points: dense.points,
      lengthMeters: dense.lengthMeters,
    });
  }
}

export function emptyTally(): Tally {
  return { kept: 0, offLand: 0, degenerate: 0 };
}

export function describeTally(
  name: string,
  rows: number,
  tally: Tally,
): string {
  return `${name} ${tally.kept} of ${rows} rows (${tally.offLand} off land, ${tally.degenerate} degenerate)`;
}

// The city owns its streets; a county row is dropped when its midpoint falls inside the city.
export async function fetchStlStreets(land: LandContext): Promise<Segment[]> {
  const { city } = await memoizedLand();
  const inCity = buildLandTest(city);
  const box = land.box;
  const [cityRows, countyRows, stateRows] = await Promise.all([
    fetchLayer<CityStreetRow>(
      "stl-city-streets",
      STL_STREET_SOURCE_URL,
      CITY_STREET_WHERE,
      "OBJECTID,StreetName,RoadType,WidthMin,SpeedLimit,Bridge",
      null,
      CITY_STREET_FLOOR,
    ),
    fetchLayer<CountyStreetRow>(
      "stl-county-streets",
      `${COUNTY_SERVICES}/1`,
      COUNTY_STREET_WHERE,
      "OBJECTID,FULL_NAME",
      null,
      COUNTY_STREET_FLOOR,
    ),
    fetchLayer<StateRoadRow>(
      "idot-functional-class",
      STATE_ROAD_SERVICE,
      STATE_ROAD_WHERE,
      "OBJECTID",
      box,
      STATE_ROAD_FLOOR,
    ),
  ]);

  const segments: Segment[] = [];
  const cityTally = emptyTally();
  for (const feature of cityRows) {
    const row = feature.properties ?? {};
    const alley = row.RoadType === "Alley";
    const bridge = !alley && row.Bridge === 1;
    const roadType = alley ? ROAD_ALLEY : bridge ? ROAD_BRIDGE : ROAD_STREET;
    appendLines(segments, feature.geometry, land.onLand, cityTally, {
      physicalId: row.OBJECTID ?? 0,
      roadType,
      streetWidth: cityRoadwayFeet(roadType, row.WidthMin ?? 0),
      postedSpeed: Math.min(255, Math.max(0, row.SpeedLimit ?? 0)),
      flags: bridge ? FLAG_STRUCTURE : 0,
      name: (row.StreetName ?? "").trim(),
    });
  }

  const countyTally = emptyTally();
  let insideCity = 0;
  for (const feature of countyRows) {
    const row = feature.properties ?? {};
    const parts = lineStringsOf(feature.geometry);
    const first = parts[0];
    if (first !== undefined && first.length > 0) {
      const [lng, lat] = first[Math.floor(first.length / 2)];
      if (inCity({ lat, lng })) {
        insideCity += 1;
        continue;
      }
    }
    appendLines(segments, feature.geometry, land.onLand, countyTally, {
      physicalId: COUNTY_ID_OFFSET + (row.OBJECTID ?? 0),
      roadType: ROAD_STREET,
      streetWidth: 0,
      postedSpeed: 0,
      flags: 0,
      name: (row.FULL_NAME ?? "").trim(),
    });
  }

  const stateTally = emptyTally();
  for (const feature of stateRows) {
    appendLines(segments, feature.geometry, land.onLand, stateTally, {
      physicalId: STATE_ROAD_ID_OFFSET + (feature.properties?.OBJECTID ?? 0),
      roadType: ROAD_STREET,
      streetWidth: 0,
      postedSpeed: 0,
      flags: 0,
      name: "",
    });
  }
  console.error(
    `  stl streets: ${describeTally("city", cityRows.length, cityTally)};` +
      ` ${describeTally("county", countyRows.length, countyTally)}, ${insideCity} more inside the city;` +
      ` ${describeTally("IDOT", stateRows.length, stateTally)}`,
  );
  return segments;
}

// The city's tree register.
export const STL_CITY_TREES_URL =
  "https://static.stlouis-mo.gov/open-data/FORESTRY/CITY_TREES.geojson";
const FOREST_PARK_SERVICE =
  "https://maps9.stlouis-mo.gov/arcgis/rest/services/FORESTRY/FORESTRY_TREES/MapServer/4";
// Floors against a truncated read: 134,055 and 14,200 rows on 2026-11-26.
const CITY_TREE_FLOOR = 130_000;
const FOREST_PARK_TREE_FLOOR = 14_000;
// A city park row this close to a Forest Park inventory trunk is the same tree.
const FOREST_PARK_DEDUP_METERS = 3;

// Inventories that name each tree's genus, from Olivette, the Botanical Garden and Tower Grove Park.
const OLIVETTE_TREE_SERVICE =
  "https://services3.arcgis.com/G53ZHa9kCVZAtZYR/arcgis/rest/services/Street_Tree_Inventory/FeatureServer/0";
const BOTANICAL_GARDEN_SERVICE =
  "https://mbggisweb01.mobot.org/server/rest/services/MBG/MBG_Plants_view_only/FeatureServer/0";
const TOWER_GROVE_SERVICE =
  "https://services.arcgis.com/QCty4ZXRXx9qyVVL/arcgis/rest/services/TowerGroveParkTreesAll_WFL/FeatureServer";
// The park's four quarters; their maxRecordCount is 1,000.
const TOWER_GROVE_LAYERS: readonly number[] = [0, 1, 2, 3];
const TOWER_GROVE_PAGE_SIZE = 1_000;
// The layer publishes no domain for STATUS. Its rows read 1 tree, 2 stump, 3 and 5 vacant planting site.
const OLIVETTE_STANDING_STATUS = 1;
// The Garden's HabitGroup for trees.
const BOTANICAL_GARDEN_TREE_HABIT = 7;
// Sublocations under glass: the Climatron, the display houses and the greenhouses.
const BOTANICAL_GARDEN_INDOORS: ReadonlySet<string> = new Set([
  "ARID",
  "CLIM",
  "GHHH",
  "KGHS",
  "KSPH",
  "LINN",
  "ON03",
  "TEMP",
  "TMED",
  "HH01",
  "HH02",
  "HH03",
  "HH04",
  ...["A", "B", "C", "D"].flatMap((row) =>
    [1, 2, 3, 4, 5, 6, 7].map((bay) => `GH${row}${bay}`),
  ),
]);
// Floors against a truncated read: 2,494, 4,490 and 1,514 to 1,867 per quarter on 2026-11-27.
const OLIVETTE_TREE_FLOOR = 2_400;
const BOTANICAL_GARDEN_TREE_FLOOR = 4_300;
const TOWER_GROVE_QUARTER_FLOOR = 1_400;
// A register row of any kind this close to one of these inventories' trunks is the same tree.
const INVENTORY_DEDUP_METERS = 3;

// The register's columns this reads.
export interface CityTreeRow {
  COMMON?: string | null;
  CONDITION?: string | null;
  DBH?: number | null;
  LOCATION_TYPE?: string | null;
}

interface ForestParkRow {
  Genus?: string | null;
  DBH?: number | null;
}

interface OlivetteTreeRow {
  BOTANICAL?: string | null;
  CONDITION?: string | null;
  EXACT_DBH?: number | null;
}

interface BotanicalGardenRow {
  TaxonName?: string | null;
  MAPSUBLOC?: string | null;
}

interface TowerGroveRow {
  Genus?: string | null;
}

// One inventory's trees with a genus, and how many of its rows named none.
interface Inventory {
  name: string;
  trees: Tree[];
  fetched: number;
  skipped: number;
}

// The inventory's rows that are placed and name a genus; neither the Garden nor Tower Grove records a dbh.
function inventoryOf<Properties>(
  name: string,
  rows: readonly GeoJsonFeature<Properties>[],
  read: (row: Properties) => { genus: string | null; dbhInches: number },
): Inventory {
  const trees: Tree[] = [];
  for (const feature of rows) {
    const point = pointOf(feature.geometry);
    const { genus, dbhInches } = read(feature.properties ?? ({} as Properties));
    if (point !== null && genus !== null) {
      trees.push({ ...point, dbhInches: Math.max(0, dbhInches), genus });
    }
  }
  return {
    name,
    trees,
    fetched: rows.length,
    skipped: rows.length - trees.length,
  };
}

async function fetchOlivetteTrees(): Promise<Inventory> {
  const rows = await fetchLayer<OlivetteTreeRow>(
    "stl-olivette-trees",
    OLIVETTE_TREE_SERVICE,
    `STATUS=${OLIVETTE_STANDING_STATUS}`,
    "OBJECTID,BOTANICAL,CONDITION,EXACT_DBH",
    null,
    OLIVETTE_TREE_FLOOR,
  );
  return inventoryOf("Olivette", rows, (row) => ({
    // A handful of standing-status rows are marked vacant all the same.
    genus:
      (row.CONDITION ?? "").trim().toLowerCase() === "vacancy"
        ? null
        : genusOfLatinName(row.BOTANICAL),
    dbhInches: row.EXACT_DBH ?? 0,
  }));
}

async function fetchBotanicalGardenTrees(): Promise<Inventory> {
  const rows = await fetchLayer<BotanicalGardenRow>(
    "stl-botanical-garden-trees",
    BOTANICAL_GARDEN_SERVICE,
    `HabitGroup=${BOTANICAL_GARDEN_TREE_HABIT}`,
    "OBJECTID,TaxonName,MAPSUBLOC",
    null,
    BOTANICAL_GARDEN_TREE_FLOOR,
  );
  return inventoryOf("Botanical Garden", rows, (row) => ({
    genus: BOTANICAL_GARDEN_INDOORS.has((row.MAPSUBLOC ?? "").trim())
      ? null
      : genusOfLatinName(row.TaxonName),
    dbhInches: 0,
  }));
}

async function fetchTowerGroveTrees(): Promise<Inventory> {
  const quarters = await Promise.all(
    TOWER_GROVE_LAYERS.map((layer) =>
      fetchLayer<TowerGroveRow>(
        `stl-tower-grove-trees-${layer}`,
        `${TOWER_GROVE_SERVICE}/${layer}`,
        "1=1",
        "OBJECTID,Genus",
        null,
        TOWER_GROVE_QUARTER_FLOOR,
        TOWER_GROVE_PAGE_SIZE,
      ),
    ),
  );
  return inventoryOf("Tower Grove Park", quarters.flat(), (row) => ({
    genus: genusOfLatinName(row.Genus),
    dbhInches: 0,
  }));
}

// Every row of the city's tree register.
export async function fetchStlCityTreeRows(): Promise<
  GeoJsonFeature<CityTreeRow>[]
> {
  const path = await cachedFile("stl-city-trees", STL_CITY_TREES_URL, () =>
    fetchBytes(STL_CITY_TREES_URL, {
      attempts: MAX_ATTEMPTS,
      timeoutMs: REQUEST_TIMEOUT_MS,
    }),
  );
  const collection = JSON.parse(await readFile(path, "utf-8")) as {
    features?: GeoJsonFeature<CityTreeRow>[];
  };
  const features = collection.features ?? [];
  if (features.length < CITY_TREE_FLOOR) {
    throw new Error(
      `the city's tree register answered ${features.length} rows, too few to be the whole of it`,
    );
  }
  return features;
}

export function pointOf(
  geometry: GeoJsonGeometry | null | undefined,
): Coord | null {
  if (geometry?.type !== "Point") {
    return null;
  }
  const [lng, lat] = geometry.coordinates;
  return Number.isFinite(lat) && Number.isFinite(lng) ? { lat, lng } : null;
}

// Trunks bucketed in cells the dedup radius wide, so a 3x3 sweep sees every candidate.
class TrunkGrid {
  private readonly cells = new Map<string, Coord[]>();
  private readonly cellLng: number;
  private readonly cellLat: number;

  constructor(
    private readonly meters: number,
    latitude: number,
  ) {
    this.cellLat = meters / METERS_PER_DEGREE_LAT;
    this.cellLng = this.cellLat / Math.cos((latitude * Math.PI) / 180);
  }

  private key(cellX: number, cellY: number): string {
    return `${cellX},${cellY}`;
  }

  add(point: Coord): void {
    const key = this.key(
      Math.floor(point.lng / this.cellLng),
      Math.floor(point.lat / this.cellLat),
    );
    const cell = this.cells.get(key);
    if (cell === undefined) {
      this.cells.set(key, [point]);
    } else {
      cell.push(point);
    }
  }

  near(point: Coord): boolean {
    const cellX = Math.floor(point.lng / this.cellLng);
    const cellY = Math.floor(point.lat / this.cellLat);
    const scaleX =
      METERS_PER_DEGREE_LAT * Math.cos((point.lat * Math.PI) / 180);
    for (let stepX = -1; stepX <= 1; stepX++) {
      for (let stepY = -1; stepY <= 1; stepY++) {
        for (const other of this.cells.get(
          this.key(cellX + stepX, cellY + stepY),
        ) ?? []) {
          const east = (other.lng - point.lng) * scaleX;
          const north = (other.lat - point.lat) * METERS_PER_DEGREE_LAT;
          if (Math.hypot(east, north) <= this.meters) {
            return true;
          }
        }
      }
    }
    return false;
  }
}

// Forest Park's, Olivette's, the Garden's and Tower Grove's inventories name the genus, so they
// replace the register's rows for those trees.
export async function fetchStlTrees(): Promise<Tree[]> {
  const [cityRows, parkRows, ...inventories] = await Promise.all([
    fetchStlCityTreeRows(),
    fetchLayer<ForestParkRow>(
      "stl-forest-park-trees",
      FOREST_PARK_SERVICE,
      "Status='Existing'",
      "OBJECTID,Genus,DBH",
      null,
      FOREST_PARK_TREE_FLOOR,
    ),
    fetchOlivetteTrees(),
    fetchBotanicalGardenTrees(),
    fetchTowerGroveTrees(),
  ]);

  const trees: Tree[] = [];
  const park = new TrunkGrid(FOREST_PARK_DEDUP_METERS, 38.64);
  for (const feature of parkRows) {
    const point = pointOf(feature.geometry);
    if (point === null) {
      continue;
    }
    park.add(point);
    trees.push({
      ...point,
      dbhInches: Math.max(0, feature.properties?.DBH ?? 0),
      genus: (feature.properties?.Genus ?? "").trim(),
    });
  }
  const inventoryTrunks = new TrunkGrid(INVENTORY_DEDUP_METERS, 38.64);
  for (const inventory of inventories) {
    for (const tree of inventory.trees) {
      inventoryTrunks.add(tree);
      trees.push(tree);
    }
  }
  const registerStart = trees.length;

  const unknownNames = new Map<string, number>();
  let notStanding = 0;
  let unplaced = 0;
  let duplicates = 0;
  let inventoryDuplicates = 0;
  for (const feature of cityRows) {
    const row = feature.properties ?? {};
    if (!isStandingTree(row.COMMON, row.CONDITION)) {
      notStanding += 1;
      continue;
    }
    const point = pointOf(feature.geometry);
    if (point === null) {
      unplaced += 1;
      continue;
    }
    if (row.LOCATION_TYPE === "Park" && park.near(point)) {
      duplicates += 1;
      continue;
    }
    if (inventoryTrunks.near(point)) {
      inventoryDuplicates += 1;
      continue;
    }
    const genus = genusOfCommonName(row.COMMON);
    if (genus === null) {
      const name = (row.COMMON ?? "").trim();
      unknownNames.set(name, (unknownNames.get(name) ?? 0) + 1);
      continue;
    }
    trees.push({ ...point, dbhInches: Math.max(0, row.DBH ?? 0), genus });
  }
  if (unknownNames.size > 0) {
    throw new Error(
      `scripts/stl-genus.ts has no genus for ${[...unknownNames].map(([name, count]) => `"${name}" (${count})`).join(", ")}`,
    );
  }
  for (const { name, trees: kept, fetched, skipped } of inventories) {
    console.error(
      `  stl trees: ${kept.length} of ${fetched} ${name} inventory rows (${skipped} unplaced, indoors or without a genus)`,
    );
  }
  console.error(
    `  stl trees: ${parkRows.length} Forest Park inventory trees and ${trees.length - registerStart} of ${cityRows.length} register rows` +
      ` (${notStanding} vacant sites or stumps, ${unplaced} unplaced, ${duplicates} Forest Park duplicates within ${FOREST_PARK_DEDUP_METERS} m,` +
      ` ${inventoryDuplicates} Olivette, Garden or Tower Grove duplicates within ${INVENTORY_DEDUP_METERS} m)`,
  );
  return trees;
}

const MULC_URL = "https://enviroatlas.epa.gov/download/SLMO_MULC_tif.zip";
const MULC_ENTRY = "SLMO_MULC_tif/SLMO_MULC/SLMO_MULC.tif";
// EnviroAtlas MULC classes: 40 tree and forest, 91 woody wetland.
export const CANOPY_CLASSES: readonly number[] = [40, 91];
const MULC_NODATA = 255;
// 1 at each canopy class's byte, so a cell's test is one read; the nodata byte is no class.
const CANOPY_BYTES = new Uint8Array(256);
for (const value of CANOPY_CLASSES) {
  CANOPY_BYTES[value] = 1;
}
const UTM_15N_EPSG = 26915;

// Meta/WRI's 1 m global canopy height model, one quadkey tile; uint8 meters on web mercator.
const CHM_URL =
  "https://dataforgood-fb-data.s3.amazonaws.com/forests/v1/alsgedi_global_v6_float/chm/023111311.tif";
export const WEB_MERCATOR_EPSG = 3857;
const MERCATOR_RADIUS_METERS = 6_378_137.0;

// As scripts/alcc.ts traces its canopy, so the two regions' polygons read alike.
export const BLOCK = 256;
export const SIMPLIFY_METERS = 0.75;
export const MINIMUM_SQUARE_METERS = 4;
const PROGRESS_ROWS = 10;

const HEIGHT_DIR = join(CACHE_DIR, "stl-chm");

// The traced canopy and the height tiles cut to its blocks.
export interface StlCanopy {
  polygons: Polygon[];
  fetched: number; // components traced, before specks were dropped
  dropped: number;
  heightTiles: string[];
}

async function mulcPath(): Promise<string> {
  return await cachedFile("enviroatlas-slmo-mulc", MULC_URL, async () => {
    const zip = await fetchBytes(MULC_URL, { attempts: MAX_ATTEMPTS });
    const raster = unzip(zip, (name) => name === MULC_ENTRY).get(MULC_ENTRY);
    if (raster === undefined) {
      throw new Error(`${MULC_URL} holds no ${MULC_ENTRY}`);
    }
    return raster;
  });
}

async function chmPath(): Promise<string> {
  return await cachedFile("meta-chm-023111311", CHM_URL, () =>
    fetchBytes(CHM_URL, { attempts: MAX_ATTEMPTS }),
  );
}

export interface GeoImage {
  getWidth(): number;
  getHeight(): number;
  getOrigin(): number[];
  getResolution(): number[];
  getGeoKeys(): Record<string, unknown> | null;
  readRasters(options: { window: number[] }): Promise<unknown>;
}

export async function openImage(path: string): Promise<GeoImage> {
  const tiff = await fromFile(path);
  return (await tiff.getImage()) as unknown as GeoImage;
}

// Checks what a wrong assumption would silently shift rather than break.
export function checkGrid(
  name: string,
  image: GeoImage,
  epsg: number,
  cellMeters: number,
): void {
  const keys = image.getGeoKeys() ?? {};
  const code = keys.ProjectedCSTypeGeoKey;
  const [resolutionX, resolutionY] = image.getResolution();
  const problems: string[] = [];
  if (code !== epsg) {
    problems.push(`EPSG ${code}, not ${epsg}`);
  }
  if (
    Math.abs(resolutionX - cellMeters) > 1e-6 ||
    Math.abs(resolutionY + cellMeters) > 1e-6
  ) {
    problems.push(`${resolutionX} x ${resolutionY} cells, not ${cellMeters}`);
  }
  if (problems.length > 0) {
    throw new Error(`${name} has moved: ${problems.join("; ")}`);
  }
}

function mercatorOf({ lat, lng }: Coord): {
  easting: number;
  northing: number;
} {
  return {
    easting: (lng * Math.PI * MERCATOR_RADIUS_METERS) / 180,
    northing:
      Math.log(Math.tan(Math.PI / 4 + (lat * Math.PI) / 360)) *
      MERCATOR_RADIUS_METERS,
  };
}

// Where a block's cell centers land in the height model's cells, by its four corners: the
// mapping bends by about a centimeter across 256 m, so bilinear between them is exact enough.
export interface BlockMapping {
  columnAt: (column: number, row: number) => number;
  rowAt: (column: number, row: number) => number;
  minColumn: number;
  maxColumn: number;
  minRow: number;
  maxRow: number;
}

export function blockMapping(
  originX: number,
  originY: number,
  chmOrigin: number[],
  chmCell: number,
  projection: Tmerc,
): BlockMapping {
  const corner = (column: number, row: number) => {
    const { easting, northing } = mercatorOf(
      inverseTmerc(projection, originX + column + 0.5, originY - row - 0.5),
    );
    return {
      column: (easting - chmOrigin[0]) / chmCell,
      row: (chmOrigin[1] - northing) / chmCell,
    };
  };
  const last = BLOCK - 1;
  const topLeft = corner(0, 0);
  const topRight = corner(last, 0);
  const bottomLeft = corner(0, last);
  const bottomRight = corner(last, last);
  const blend = (key: "column" | "row", column: number, row: number) => {
    const across = column / last;
    const down = row / last;
    return (
      (1 - down) * ((1 - across) * topLeft[key] + across * topRight[key]) +
      down * ((1 - across) * bottomLeft[key] + across * bottomRight[key])
    );
  };
  const corners = [topLeft, topRight, bottomLeft, bottomRight];
  return {
    columnAt: (column, row) => blend("column", column, row),
    rowAt: (column, row) => blend("row", column, row),
    minColumn: Math.floor(Math.min(...corners.map(({ column }) => column))),
    maxColumn: Math.ceil(Math.max(...corners.map(({ column }) => column))),
    minRow: Math.floor(Math.min(...corners.map(({ row }) => row))),
    maxRow: Math.ceil(Math.max(...corners.map(({ row }) => row))),
  };
}

// A block key, row-major past any column the land cover has.
export const BLOCK_KEY_STRIDE = 1_000_000;

// The blocks the land can reach: those its boundary might run through, one block either side, and
// those whose center is on land. Any other block's canopy is all off land, which the cut drops.
export function landBlocks(
  land: readonly Polygon[],
  originX: number,
  originY: number,
  rows: { first: number; last: number },
  columns: { first: number; last: number },
  projection: Tmerc,
): Set<number> {
  const blocks = new Set<number>();
  const blockOf = ({ lat, lng }: Coord) => {
    const { x: easting, y: northing } = forwardTmerc(projection, lng, lat);
    return {
      column: Math.floor((easting - originX) / BLOCK),
      row: Math.floor((originY - northing) / BLOCK),
    };
  };
  for (const polygon of land) {
    for (const ring of polygon) {
      for (let index = 0; index < ring.length; index++) {
        const from = blockOf(ring[index]);
        const to = blockOf(ring[(index + 1) % ring.length]);
        for (
          let row = Math.min(from.row, to.row) - 1;
          row <= Math.max(from.row, to.row) + 1;
          row++
        ) {
          for (
            let column = Math.min(from.column, to.column) - 1;
            column <= Math.max(from.column, to.column) + 1;
            column++
          ) {
            blocks.add(row * BLOCK_KEY_STRIDE + column);
          }
        }
      }
    }
  }
  const onLand = buildLandTest([...land]);
  for (let row = rows.first; row <= rows.last; row++) {
    for (let column = columns.first; column <= columns.last; column++) {
      const key = row * BLOCK_KEY_STRIDE + column;
      if (
        !blocks.has(key) &&
        onLand(
          inverseTmerc(
            projection,
            originX + (column + 0.5) * BLOCK,
            originY - (row + 0.5) * BLOCK,
          ),
        )
      ) {
        blocks.add(key);
      }
    }
  }
  return blocks;
}

const TRACE_CACHE = "stl-canopy-trace";

// What the trace's cache entry says beside its polygons, which go in a binary file of their own.
interface TraceEntry {
  fetched: number;
  dropped: number;
  heightTiles: string[];
  polygons: number;
}

function tracePath(key: string): string {
  const digest = createHash("sha256").update(key).digest("hex").slice(0, 16);
  return join(CACHE_DIR, `${TRACE_CACHE}.${digest}.bin`);
}

// Counts, rings per polygon, points per ring, then each point's latitude and longitude as float64.
export function encodeTrace(polygons: readonly Polygon[]): Uint8Array {
  let rings = 0;
  let points = 0;
  for (const polygon of polygons) {
    rings += polygon.length;
    for (const ring of polygon) {
      points += ring.length;
    }
  }
  const counts = 2 + polygons.length + rings;
  const coordOffset = Math.ceil((counts * 4) / 8) * 8;
  const buffer = new ArrayBuffer(coordOffset + points * 16);
  const header = new Uint32Array(buffer, 0, counts);
  const coords = new Float64Array(buffer, coordOffset, points * 2);
  header[0] = polygons.length;
  header[1] = rings;
  let ringAt = 2 + polygons.length;
  let coordAt = 0;
  polygons.forEach((polygon, index) => {
    header[2 + index] = polygon.length;
    for (const ring of polygon) {
      header[ringAt++] = ring.length;
      for (const { lat, lng } of ring) {
        coords[coordAt++] = lat;
        coords[coordAt++] = lng;
      }
    }
  });
  return new Uint8Array(buffer);
}

export function decodeTrace(bytes: Uint8Array): Polygon[] {
  const buffer = bytes.buffer.slice(
    bytes.byteOffset,
    bytes.byteOffset + bytes.byteLength,
  );
  const [polygonCount, ringCount] = new Uint32Array(buffer, 0, 2);
  const counts = 2 + polygonCount + ringCount;
  const header = new Uint32Array(buffer, 0, counts);
  const coords = new Float64Array(buffer, Math.ceil((counts * 4) / 8) * 8);
  const polygons: Polygon[] = [];
  let ringAt = 2 + polygonCount;
  let coordAt = 0;
  for (let index = 0; index < polygonCount; index++) {
    const polygon: Polygon = [];
    for (let ring = 0; ring < header[2 + index]; ring++) {
      const length = header[ringAt++];
      const points: Coord[] = new Array(length);
      for (let point = 0; point < length; point++) {
        points[point] = { lat: coords[coordAt++], lng: coords[coordAt++] };
      }
      polygon.push(points);
    }
    polygons.push(polygon);
  }
  return polygons;
}

// A held trace whose height tiles are all still on disk, else null.
async function heldTrace(key: string): Promise<StlCanopy | null> {
  const entry = await readEntry<TraceEntry>(TRACE_CACHE, key);
  if (entry === null) {
    return null;
  }
  const { fetched, dropped, heightTiles, polygons: count } = entry.value;
  const present = await Promise.all(
    heightTiles.map((path) =>
      access(path).then(
        () => true,
        () => false,
      ),
    ),
  );
  const bytes = present.every(Boolean)
    ? await readFile(tracePath(key)).catch(() => null)
    : null;
  const polygons = bytes === null ? null : decodeTrace(bytes);
  if (polygons === null || polygons.length !== count) {
    return null;
  } else {
    return { polygons, fetched, dropped, heightTiles };
  }
}

// Cached on the two rasters, the land and the trace's constants: tracing takes minutes.
async function traceStlCanopy(): Promise<StlCanopy> {
  const land = await fetchStlLand();
  const key = JSON.stringify({
    mulc: MULC_URL,
    chm: CHM_URL,
    land: createHash("sha256").update(JSON.stringify(land)).digest("hex"),
    block: BLOCK,
    simplifyMeters: SIMPLIFY_METERS,
    minimumSquareMeters: MINIMUM_SQUARE_METERS,
    canopyClasses: CANOPY_CLASSES,
    nodata: MULC_NODATA,
  });
  const held = await heldTrace(key);
  if (held !== null) {
    console.error(
      `  ${TRACE_CACHE}: ${held.polygons.length} polygons from .cache`,
    );
    return held;
  }
  const traced = await traceCanopyBlocks(land);
  await writeAtomic(tracePath(key), encodeTrace(traced.polygons));
  const entry: TraceEntry = {
    fetched: traced.fetched,
    dropped: traced.dropped,
    heightTiles: traced.heightTiles,
    polygons: traced.polygons.length,
  };
  await writeEntry(TRACE_CACHE, key, entry);
  return traced;
}

// Traced per 256 m block of the land-cover grid; each block that keeps canopy on land also gets
// its heights, nearest-cell resampled from the mercator height model onto the same grid.
async function traceCanopyBlocks(land: Polygon[]): Promise<StlCanopy> {
  const started = performance.now();
  const cut = landCutter(land);
  const box = boxOf(land);
  const [mulc, chm] = await Promise.all([
    openImage(await mulcPath()),
    openImage(await chmPath()),
  ]);
  checkGrid("the EnviroAtlas land cover", mulc, UTM_15N_EPSG, 1);
  const chmCell = chm.getResolution()[0];
  checkGrid("the Meta canopy height tile", chm, WEB_MERCATOR_EPSG, chmCell);
  const [originX, originY] = mulc.getOrigin();
  const chmOrigin = chm.getOrigin();
  await mkdir(HEIGHT_DIR, { recursive: true });

  // A lon/lat box isn't a grid rectangle, so take the projected corners' extremes.
  const corners = [
    forwardTmerc(UTM_15N, box.west, box.south),
    forwardTmerc(UTM_15N, box.east, box.south),
    forwardTmerc(UTM_15N, box.west, box.north),
    forwardTmerc(UTM_15N, box.east, box.north),
  ];
  const firstColumn = Math.max(
    0,
    Math.floor(
      (Math.min(...corners.map(({ x: easting }) => easting)) - originX) / BLOCK,
    ),
  );
  const lastColumn = Math.min(
    Math.floor((mulc.getWidth() - 1) / BLOCK),
    Math.floor(
      (Math.max(...corners.map(({ x: easting }) => easting)) - originX) / BLOCK,
    ),
  );
  const firstRow = Math.max(
    0,
    Math.floor(
      (originY - Math.max(...corners.map(({ y: northing }) => northing))) /
        BLOCK,
    ),
  );
  const lastRow = Math.min(
    Math.floor((mulc.getHeight() - 1) / BLOCK),
    Math.floor(
      (originY - Math.min(...corners.map(({ y: northing }) => northing))) /
        BLOCK,
    ),
  );
  const across = lastColumn - firstColumn + 1;
  const down = lastRow - firstRow + 1;
  const reached = landBlocks(
    land,
    originX,
    originY,
    { first: firstRow, last: lastRow },
    { first: firstColumn, last: lastColumn },
    UTM_15N,
  );
  console.error(
    `  stl canopy: ${across * down} blocks (${across} x ${down}) of ${BLOCK} m, ${reached.size} the land reaches`,
  );

  const result: StlCanopy = {
    polygons: [],
    fetched: 0,
    dropped: 0,
    heightTiles: [],
  };
  let canopyCells = 0;
  let offLand = 0;
  const mask = new Uint8Array(BLOCK * BLOCK);
  const heights = new Float32Array(BLOCK * BLOCK);
  const grid: Grid = {
    originX,
    originY,
    width: BLOCK,
    height: BLOCK,
    cellMeters: 1,
    projection: UTM_15N,
  };
  for (let blockRow = firstRow; blockRow <= lastRow; blockRow++) {
    const reaches = (blockColumn: number) =>
      reached.has(blockRow * BLOCK_KEY_STRIDE + blockColumn);
    let rowReached = false;
    for (let column = firstColumn; column <= lastColumn; column++) {
      rowReached ||= reaches(column);
    }
    if (!rowReached) {
      continue;
    }
    const stripLeft = firstColumn * BLOCK;
    const stripTop = blockRow * BLOCK;
    const stripWidth =
      Math.min(mulc.getWidth(), (lastColumn + 1) * BLOCK) - stripLeft;
    const stripHeight = Math.min(mulc.getHeight(), stripTop + BLOCK) - stripTop;
    const [cover] = (await mulc.readRasters({
      window: [
        stripLeft,
        stripTop,
        stripLeft + stripWidth,
        stripTop + stripHeight,
      ],
    })) as Uint8Array[];

    const mappings = new Map<number, BlockMapping>();
    let chmLeft = Number.POSITIVE_INFINITY;
    let chmRight = Number.NEGATIVE_INFINITY;
    let chmTop = Number.POSITIVE_INFINITY;
    let chmBottom = Number.NEGATIVE_INFINITY;
    const kept: number[] = [];
    for (
      let blockColumn = firstColumn;
      blockColumn <= lastColumn;
      blockColumn++
    ) {
      if (!reaches(blockColumn)) {
        continue;
      }
      const left = (blockColumn - firstColumn) * BLOCK;
      const width = Math.min(BLOCK, stripWidth - left);
      mask.fill(0);
      let covered = 0;
      for (let row = 0; row < stripHeight; row++) {
        for (let column = 0; column < width; column++) {
          if (CANOPY_BYTES[cover[row * stripWidth + left + column]] === 1) {
            mask[row * BLOCK + column] = 1;
            covered += 1;
          }
        }
      }
      if (covered === 0) {
        continue;
      }
      const traced = polygonsOfMask(
        mask,
        BLOCK,
        BLOCK,
        SIMPLIFY_METERS,
        MINIMUM_SQUARE_METERS,
      );
      let onLand = 0;
      for (const rings of traced.polygons) {
        const polygon: Polygon = rings.map((ring) =>
          ringToCoords(ring, grid, blockColumn * BLOCK, blockRow * BLOCK),
        );
        const { pieces } = await cut(polygon);
        if (pieces.length === 0) {
          offLand += 1;
        }
        for (const piece of pieces) {
          result.polygons.push(piece);
          onLand += 1;
        }
      }
      result.fetched += traced.polygons.length + traced.dropped;
      result.dropped += traced.dropped;
      canopyCells += traced.cells;
      if (onLand === 0) {
        continue;
      }
      kept.push(blockColumn);
      const mapping = blockMapping(
        originX + blockColumn * BLOCK,
        originY - blockRow * BLOCK,
        chmOrigin,
        chmCell,
        UTM_15N,
      );
      mappings.set(blockColumn, mapping);
      chmLeft = Math.min(chmLeft, mapping.minColumn);
      chmRight = Math.max(chmRight, mapping.maxColumn);
      chmTop = Math.min(chmTop, mapping.minRow);
      chmBottom = Math.max(chmBottom, mapping.maxRow);
    }

    if (kept.length > 0) {
      const left = Math.max(0, chmLeft);
      const top = Math.max(0, chmTop);
      const right = Math.min(chm.getWidth(), chmRight + 1);
      const bottom = Math.min(chm.getHeight(), chmBottom + 1);
      const [canopyMeters] = (await chm.readRasters({
        window: [left, top, right, bottom],
      })) as Uint8Array[];
      const chmWidth = right - left;
      for (const blockColumn of kept) {
        const mapping = mappings.get(blockColumn) as BlockMapping;
        for (let row = 0; row < BLOCK; row++) {
          for (let column = 0; column < BLOCK; column++) {
            const sourceColumn =
              Math.floor(mapping.columnAt(column, row)) - left;
            const sourceRow = Math.floor(mapping.rowAt(column, row)) - top;
            heights[row * BLOCK + column] =
              sourceColumn >= 0 &&
              sourceColumn < chmWidth &&
              sourceRow >= 0 &&
              sourceRow < bottom - top
                ? canopyMeters[sourceRow * chmWidth + sourceColumn]
                : Number.NaN;
          }
        }
        const path = join(HEIGHT_DIR, `${blockRow}-${blockColumn}.tif`);
        await writeAtomic(
          path,
          encodeFloatTiff(
            heights,
            BLOCK,
            BLOCK,
            originX + blockColumn * BLOCK,
            originY - blockRow * BLOCK,
            1,
          ),
        );
        result.heightTiles.push(path);
      }
    }
    const done = blockRow - firstRow + 1;
    if (done % PROGRESS_ROWS === 0 || done === down) {
      console.error(
        `  [${((performance.now() - started) / 1000).toFixed(1).padStart(6)}s] stl canopy: ${done}/${down} block rows, ${result.polygons.length} polygons, ${result.heightTiles.length} height tiles`,
      );
    }
  }
  console.error(
    `  stl canopy: ${result.polygons.length} polygons, ${(canopyCells / 1e6).toFixed(2)} km² of canopy in the scanned blocks, on land or off` +
      ` (${result.dropped} specks under ${MINIMUM_SQUARE_METERS} m² dropped, ${offLand} components off the land),` +
      ` ${result.heightTiles.length} height tiles`,
  );
  return result;
}

// Memoized: the canopy and the height stages both ask, and tracing takes minutes.
let stlCanopyRun: Promise<StlCanopy> | null = null;

// The region's canopy, traced once per run.
export function stlCanopy(): Promise<StlCanopy> {
  stlCanopyRun ??= traceStlCanopy();
  return stlCanopyRun;
}

const SIDEWALK_SERVICE =
  "https://services2.arcgis.com/w657bnjzrjguNyOy/arcgis/rest/services/Sidewalks/FeatureServer/0";
// MSD's public sidewalks, one line per sidewalk; the layer also holds private walks and driveways.
const SIDEWALK_WHERE = "IGDS_LAYER='PUBSIDEWALK'";
// 236,828 on 2026-11-26.
const SIDEWALK_PIECE_FLOOR = 230_000;
const STATION_METERS = 15;
const SURVEYED_FRACTION = 0.5;
const PARALLEL_DEGREES = 30; // mod 180: a line may be digitized either way round
const EDGE_GRID_METERS = 20;
// A line nearer the centerline than this is the street's own median or a crossing, not a side.
const MIN_LATERAL_METERS = 1;
// Holds the -3..+3 m mode of the measured miss histogram, past which its tail runs flat at ~1% a
// meter; `bun run scripts/stl.ts` prints it.
export const EDGE_TOLERANCE_METERS = 4;

// A probe: a station on the centerline, its direction, and the side (1 left, -1 right) asked about.
interface Probe {
  x: number;
  y: number;
  alongX: number;
  alongY: number;
  side: number;
}

// Interleaved x1, y1, x2, y2 in scripts/planar.ts's frame, bucketed by grid cell.
export class EdgeIndex {
  private readonly cells = new Map<number, number[]>();
  private readonly coords: number[] = [];

  private static key(cellX: number, cellY: number): number {
    return cellX * 1_000_003 + cellY;
  }

  get pieces(): number {
    return this.coords.length / 4;
  }

  add(fromX: number, fromY: number, toX: number, toY: number): void {
    const piece = this.coords.length / 4;
    this.coords.push(fromX, fromY, toX, toY);
    for (
      let cellX = Math.floor(Math.min(fromX, toX) / EDGE_GRID_METERS);
      cellX <= Math.floor(Math.max(fromX, toX) / EDGE_GRID_METERS);
      cellX++
    ) {
      for (
        let cellY = Math.floor(Math.min(fromY, toY) / EDGE_GRID_METERS);
        cellY <= Math.floor(Math.max(fromY, toY) / EDGE_GRID_METERS);
        cellY++
      ) {
        const key = EdgeIndex.key(cellX, cellY);
        const cell = this.cells.get(key);
        if (cell === undefined) {
          this.cells.set(key, [piece]);
        } else {
          cell.push(piece);
        }
      }
    }
  }

  // Signed meters from `offset` out to the nearest parallel line on the probe's side, along the
  // normal; Infinity when none lies within `reach` of the offset point.
  lateralMiss(probe: Probe, offset: number, reach: number): number {
    const { x, y, alongX, alongY, side } = probe;
    const normalX = -alongY * side;
    const normalY = alongX * side;
    const atX = x + normalX * offset;
    const atY = y + normalY * offset;
    const cosLimit = Math.cos((PARALLEL_DEGREES * Math.PI) / 180);
    let best = Number.POSITIVE_INFINITY;
    let bestMiss = Number.POSITIVE_INFINITY;
    const ring = Math.ceil(reach / EDGE_GRID_METERS);
    const centerX = Math.floor(atX / EDGE_GRID_METERS);
    const centerY = Math.floor(atY / EDGE_GRID_METERS);
    for (let cellX = centerX - ring; cellX <= centerX + ring; cellX++) {
      for (let cellY = centerY - ring; cellY <= centerY + ring; cellY++) {
        for (const piece of this.cells.get(EdgeIndex.key(cellX, cellY)) ?? []) {
          const fromX = this.coords[piece * 4];
          const fromY = this.coords[piece * 4 + 1];
          const edgeX = this.coords[piece * 4 + 2] - fromX;
          const edgeY = this.coords[piece * 4 + 3] - fromY;
          const length = Math.hypot(edgeX, edgeY);
          if (
            length === 0 ||
            Math.abs((edgeX * alongX + edgeY * alongY) / length) < cosLimit
          ) {
            continue;
          }
          const along = Math.max(
            0,
            Math.min(
              1,
              ((atX - fromX) * edgeX + (atY - fromY) * edgeY) /
                (length * length),
            ),
          );
          const nearX = fromX + along * edgeX;
          const nearY = fromY + along * edgeY;
          const lateral = (nearX - x) * normalX + (nearY - y) * normalY;
          if (lateral < MIN_LATERAL_METERS) {
            continue;
          }
          const distance = Math.hypot(nearX - atX, nearY - atY);
          if (distance < best && distance <= reach) {
            best = distance;
            bestMiss = lateral - offset;
          }
        }
      }
    }
    return bestMiss;
  }
}

// MSD's public sidewalks, indexed for the per-side survey.
export async function fetchSidewalkEdges(): Promise<EdgeIndex> {
  const features = await fetchLayer<unknown>(
    "msd-public-sidewalks",
    SIDEWALK_SERVICE,
    SIDEWALK_WHERE,
    "OBJECTID",
    null,
    SIDEWALK_PIECE_FLOOR,
  );
  const index = new EdgeIndex();
  for (const feature of features) {
    for (const line of lineStringsOf(feature.geometry)) {
      for (let at = 1; at < line.length; at++) {
        index.add(
          projectX(line[at - 1][0]),
          projectY(line[at - 1][1]),
          projectX(line[at][0]),
          projectY(line[at][1]),
        );
      }
    }
  }
  console.error(
    `  stl survey: ${features.length} MSD public sidewalk lines, ${index.pieces} pieces`,
  );
  return index;
}

// Per side, each station's signed miss from the assumed sidewalk center to the nearest line.
export function sideMisses(
  segment: SidedSegment,
  edges: EdgeIndex,
  reach: number,
): [number[], number[]] {
  const halfOffset = halfOffsetMeters(segment);
  const left: number[] = [];
  const right: number[] = [];
  for (const station of stations(segment.points, STATION_METERS)) {
    left.push(edges.lateralMiss({ ...station, side: 1 }, halfOffset, reach));
    right.push(edges.lateralMiss({ ...station, side: -1 }, halfOffset, reach));
  }
  return [left, right];
}

function stateOf(misses: readonly number[], tolerance: number): SideState {
  const hits = misses.filter((miss) => Math.abs(miss) <= tolerance).length;
  return misses.length > 0 && hits / misses.length >= SURVEYED_FRACTION
    ? "paved"
    : "bare";
}

// MSD maps public sidewalks across the city and county, so no line means bare; an alley has none
// whatever lines its probes reach; Illinois is unstated.
export function edgeSurvey(edges: EdgeIndex, tolerance: number): Survey {
  return (segment) => {
    if (segment.physicalId >= STATE_ROAD_ID_OFFSET) {
      return { left: "unstated", right: "unstated" };
    } else if (segment.roadType === ROAD_ALLEY) {
      return { left: "bare", right: "bare" };
    } else {
      const [left, right] = sideMisses(segment, edges, tolerance);
      return {
        left: stateOf(left, tolerance),
        right: stateOf(right, tolerance),
      };
    }
  };
}

// The region's per-side sidewalk survey, at the tolerance the report settled on.
export const STL_SURVEY = async (): Promise<Survey> =>
  edgeSurvey(await fetchSidewalkEdges(), EDGE_TOLERANCE_METERS);

// The city's ids sit under the county offset, the county's under the state's.
function regionOf(segment: SidedSegment): string {
  const width = segment.streetWidth === 0 ? "assumed width" : "own width";
  if (segment.physicalId >= COUNTY_ID_OFFSET) {
    return `county, ${width}`;
  } else {
    return `city, ${width}`;
  }
}

const HISTOGRAM_BIN_METERS = 1;
const HISTOGRAM_REACH_METERS = 12;
const REPORT_TOLERANCES = [1, 2, 3, 4, 5, 6, 8];

/** Print the signed miss histogram and the paved share at a few tolerances, per named group of streets. */
export function reportSurvey(
  streets: readonly SidedSegment[],
  edges: EdgeIndex,
  groupOf: (segment: SidedSegment) => string,
): void {
  const bins = HISTOGRAM_REACH_METERS / HISTOGRAM_BIN_METERS;
  const histograms = new Map<string, number[]>();
  const pavedKm = new Map<string, number[]>();
  const totalKm = new Map<string, number>();
  for (const street of streets) {
    // Alleys carry no sidewalk by design, and the graph demotes them to their centerline.
    if (
      halfOffsetMeters(street) === 0 ||
      street.roadType === ROAD_ALLEY ||
      street.physicalId >= STATE_ROAD_ID_OFFSET
    ) {
      continue;
    }
    const region = groupOf(street);
    const [left, right] = sideMisses(street, edges, HISTOGRAM_REACH_METERS);
    // Bin 0 is "none within reach"; then -reach..reach.
    const histogram = histograms.get(region) ?? new Array(2 * bins + 1).fill(0);
    for (const miss of [...left, ...right]) {
      histogram[
        Number.isFinite(miss)
          ? 1 +
            Math.min(
              2 * bins - 1,
              Math.floor(
                (miss + HISTOGRAM_REACH_METERS) / HISTOGRAM_BIN_METERS,
              ),
            )
          : 0
      ] += 1;
    }
    histograms.set(region, histogram);
    const km = street.lengthMeters / 1000;
    totalKm.set(region, (totalKm.get(region) ?? 0) + 2 * km);
    const paved = pavedKm.get(region) ?? REPORT_TOLERANCES.map(() => 0);
    REPORT_TOLERANCES.forEach((tolerance, at) => {
      paved[at] +=
        km *
        ((stateOf(left, tolerance) === "paved" ? 1 : 0) +
          (stateOf(right, tolerance) === "paved" ? 1 : 0));
    });
    pavedKm.set(region, paved);
  }
  for (const [region, histogram] of [...histograms].sort()) {
    const total = histogram.reduce((sum, count) => sum + count, 0);
    console.error(
      `${region}: miss from the assumed sidewalk center to the nearest same-side line (+ outward)`,
    );
    histogram.forEach((count, bin) => {
      const label =
        bin === 0
          ? "none"
          : `${(-HISTOGRAM_REACH_METERS + (bin - 1) * HISTOGRAM_BIN_METERS).toFixed(0)}`;
      console.error(
        `  ${label.padStart(5)} ${((100 * count) / total).toFixed(1).padStart(5)}% ${"#".repeat(Math.round((200 * count) / total))}`,
      );
    });
    const paved = pavedKm.get(region) ?? [];
    const sideKm = totalKm.get(region) ?? 1;
    console.error(
      `${region}: paved share of ${sideKm.toFixed(0)} side-km by tolerance: ${REPORT_TOLERANCES.map(
        (tolerance, at) =>
          `${tolerance} m ${((100 * paved[at]) / sideKm).toFixed(1)}%`,
      ).join(", ")}`,
    );
  }
}

if (import.meta.main) {
  const land = await fetchStlLand();
  reportSurvey(
    await fetchStlStreets({ onLand: buildLandTest(land), box: boxOf(land) }),
    await fetchSidewalkEdges(),
    regionOf,
  );
}
