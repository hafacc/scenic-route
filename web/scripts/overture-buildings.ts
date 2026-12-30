// Footprints measured off a LiDAR flight by `tiler ndsm`, one entry per area: Overture's (ODbL), and
// St. Louis's own, whose published heights miss the towers on a block-sized footprint.
// East Bay: Overture's machine-learned heights cap out at 32.5 m, so the 2021 flight measures them.

import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { type DuckDBConnection, DuckDBInstance } from "@duckdb/node-api";
import { cached } from "./cache";
import type { HeightedBuilding } from "./geometry";
import { buildLandTest } from "./land-filter";
import {
  CAMDEN_WINDOW,
  EAST_BAY_WINDOW,
  EAST_ST_LOUIS_WINDOW,
  type LidarWindow,
  ST_LOUIS_COUNTY_WINDOW,
} from "./lidar";
import type { Polygon } from "./overpass";
import { fetchPhlOutlines, insideAdded } from "./phl-land";
import type { Coord } from "./socrata";
import { fetchStlOutlines } from "./stl";
import { fetchStlCityBuildings } from "./stl-city-buildings";

// Pinned per area so a rebuild reads the rows the counts in scripts/README.md were measured against.
// Overture keeps only its last two releases, so an old pin rebuilds only from .cache.
const EAST_BAY_RELEASE = process.env.OVERTURE_RELEASE || "2026-08-19.0";
const ST_LOUIS_RELEASE = process.env.OVERTURE_RELEASE || "2026-11-18.0";
const CAMDEN_RELEASE = process.env.OVERTURE_RELEASE || "2026-12-16.0";
const OVERTURE_BUCKET = "s3://overturemaps-us-west-2/release";

function buildingsParquet(release: string): string {
  return `${OVERTURE_BUCKET}/${release}/theme=buildings/type=building/*.parquet`;
}

const DIVISIONS_PARQUET = `${OVERTURE_BUCKET}/${EAST_BAY_RELEASE}/theme=divisions/type=division_area/*.parquet`;

// The tiler's input and output, named for the area; gitignored build glue.
const BUILD_DIR = join(import.meta.dirname, "..", ".build");

// Unioned, so a building on the line between two of them is one building.
const EAST_BAY_DIVISIONS = [
  "Albany",
  "Berkeley",
  "Emeryville",
  "Oakland",
  "Piedmont",
  "Alameda",
  "San Leandro",
];
const DIVISION_SUBTYPE = "locality";

// Towers built after the flight measure far under their OSM tag; real ones measure >= 0.93.
const OSM_PATCH_RATIO = 0.7;

// One building outline and what is known of its height before the LiDAR is read.
export interface Footprint {
  polygon: Polygon;
  name: string | null;
  heightMeters: number | null;
  surveyed: boolean; // an OSM tag or a city survey rather than a model's guess
}

// From `tiler ndsm`; missing where the surface model held no cell under the footprint.
export interface Reading {
  feature: number;
  roofMeters?: number;
  baseMeters?: number;
  cells: number;
}

interface GeoJsonPolygon {
  type: string;
  coordinates: number[][][] | number[][][][];
}

function sqlText(value: string): string {
  return `'${value.replace(/'/g, "''")}'`;
}

// Intersection, not containment: a locality's box can be wider than the window.
function outlineSql(): string {
  const names = EAST_BAY_DIVISIONS.map(sqlText).join(", ");
  return `SELECT geometry FROM read_parquet(${sqlText(DIVISIONS_PARQUET)})
    WHERE country = 'US'
      AND class = 'land'
      AND subtype = ${sqlText(DIVISION_SUBTYPE)}
      AND names.primary IN (${names})
      AND bbox.xmin < ${EAST_BAY_WINDOW.east} AND bbox.xmax > ${EAST_BAY_WINDOW.west}
      AND bbox.ymin < ${EAST_BAY_WINDOW.north} AND bbox.ymax > ${EAST_BAY_WINDOW.south}`;
}

// A height with its own non-OSM source entry is a model's; one with none came with the OSM feature.
const BUILDING_COLUMNS = `ST_AsGeoJSON(building.geometry) AS geometry,
      building.names.primary AS name,
      building.height AS height,
      len(
        list_filter(
          building.sources,
          lambda source: source.property = '/properties/height'
            AND source.dataset <> 'OpenStreetMap'
        )
      ) = 0 AS surveyed`;

function insideSql(window: LidarWindow): string {
  return `building.bbox.xmin > ${window.west}
      AND building.bbox.xmax < ${window.east}
      AND building.bbox.ymin > ${window.south}
      AND building.bbox.ymax < ${window.north}`;
}

function buildingsSql(): string {
  return `WITH outline AS (SELECT ST_Union_Agg(geometry) AS geometry FROM (${outlineSql()}))
    SELECT
      ${BUILDING_COLUMNS}
    FROM read_parquet(${sqlText(buildingsParquet(EAST_BAY_RELEASE))}) AS building, outline
    WHERE ${insideSql(EAST_BAY_WINDOW)}
      AND ST_Intersects(outline.geometry, building.geometry)`;
}

// The window only: the outlines are cut in TypeScript, where the land already is.
function windowSql(release: string, window: LidarWindow): string {
  return `SELECT
      ${BUILDING_COLUMNS}
    FROM read_parquet(${sqlText(buildingsParquet(release))}) AS building
    WHERE ${insideSql(window)}`;
}

async function connect(): Promise<DuckDBConnection> {
  const instance = await DuckDBInstance.create(":memory:");
  const connection = await instance.connect();
  await connection.run(
    "INSTALL httpfs; LOAD httpfs; INSTALL spatial; LOAD spatial; SET s3_region='us-west-2';",
  );
  return connection;
}

function toParts(geometry: GeoJsonPolygon): Polygon[] {
  const parts =
    geometry.type === "MultiPolygon"
      ? (geometry.coordinates as number[][][][])
      : [geometry.coordinates as number[][][]];
  return parts.map((part) =>
    part.map((ring) => ring.map(([lng, lat]) => ({ lat, lng }))),
  );
}

async function readFootprints(
  connection: DuckDBConnection,
  sql: string,
): Promise<Footprint[]> {
  const reader = await connection.runAndReadAll(sql);
  const footprints: Footprint[] = [];
  for (const row of reader.getRowObjects()) {
    const geometry = JSON.parse(String(row.geometry)) as GeoJsonPolygon;
    const height =
      typeof row.height === "number" && Number.isFinite(row.height)
        ? row.height
        : null;
    for (const polygon of toParts(geometry)) {
      if ((polygon[0]?.length ?? 0) >= 4) {
        footprints.push({
          polygon,
          name: typeof row.name === "string" ? row.name : null,
          heightMeters: height,
          surveyed: row.surveyed === true,
        });
      }
    }
  }
  return footprints;
}

// One per disjoint part, cached against the query, so a changed release or window misses.
async function fetchEastBayFootprints(): Promise<Footprint[]> {
  const sql = buildingsSql();
  return await cached("east-bay-buildings", sql, async () => {
    const connection = await connect();
    try {
      const outlines = await connection.runAndReadAll(
        `SELECT count(*) AS found FROM (${outlineSql()})`,
      );
      const found = Number(outlines.getRowObjects()[0].found);
      if (found !== EAST_BAY_DIVISIONS.length) {
        // Overture renames divisions between releases, which would silently drop a city.
        throw new Error(
          `${found} outlines found for ${EAST_BAY_DIVISIONS.length} named cities`,
        );
      }
      return await readFootprints(connection, sql);
    } finally {
      connection.closeSync();
    }
  });
}

// Both St. Louis areas in one read.
const ST_LOUIS_WINDOW: LidarWindow = {
  west: ST_LOUIS_COUNTY_WINDOW.west,
  south: ST_LOUIS_COUNTY_WINDOW.south,
  east: EAST_ST_LOUIS_WINDOW.east,
  north: ST_LOUIS_COUNTY_WINDOW.north,
};

async function readWindow(
  cacheName: string,
  release: string,
  window: LidarWindow,
): Promise<Footprint[]> {
  const sql = windowSql(release, window);
  return await cached(cacheName, sql, async () => {
    const connection = await connect();
    try {
      return await readFootprints(connection, sql);
    } finally {
      connection.closeSync();
    }
  });
}

// Memoized: both St. Louis areas filter the one read, and parsing it twice is most of the cost.
let stLouisFootprints: Promise<Footprint[]> | null = null;

function fetchStLouisFootprints(): Promise<Footprint[]> {
  stLouisFootprints ??= readWindow(
    "stl-overture-buildings",
    ST_LOUIS_RELEASE,
    ST_LOUIS_WINDOW,
  );
  return stLouisFootprints;
}

// The mean of a polygon's outer ring's vertices.
export function vertexMean(polygon: Polygon): Coord {
  const outer = polygon[0];
  let lat = 0;
  let lng = 0;
  for (const point of outer) {
    lat += point.lat;
    lng += point.lng;
  }
  return { lat: lat / outer.length, lng: lng / outer.length };
}

// By the footprint's middle; inside the city's line its own layer has the buildings.
async function stLouisPart(
  part: "county" | "eastStLouis",
): Promise<Footprint[]> {
  const { land, city, eastStLouis } = await fetchStlOutlines();
  const onLand = buildLandTest(land);
  const inCity = buildLandTest(city);
  const inEastStLouis = buildLandTest(eastStLouis);
  return (await fetchStLouisFootprints()).filter((footprint) => {
    const middle = vertexMean(footprint.polygon);
    if (!onLand(middle) || inCity(middle)) {
      return false;
    } else {
      return inEastStLouis(middle) === (part === "eastStLouis");
    }
  });
}

// The city's own height stands in for a surveyed one.
async function stLouisCityFootprints(): Promise<Footprint[]> {
  return (await fetchStlCityBuildings()).map(({ polygon, heightMeters }) => ({
    polygon,
    name: null,
    heightMeters,
    surveyed: true,
  }));
}

async function camdenFootprints(): Promise<Footprint[]> {
  const { land } = await fetchPhlOutlines();
  const onLand = buildLandTest(land);
  const inCamden = await insideAdded("camden");
  const footprints = await readWindow(
    "camden-overture-buildings",
    CAMDEN_RELEASE,
    CAMDEN_WINDOW,
  );
  return footprints.filter((footprint) => {
    const middle = vertexMean(footprint.polygon);
    return onLand(middle) && inCamden(middle);
  });
}

interface FootprintArea {
  label: string; // for log lines
  footprints: () => Promise<Footprint[]>;
  command: string; // the package.json script that measures it
  // A tag over this is a typo rather than a tower built after the flight, and patches nothing.
  tallestMeters?: number;
}

// Clayton's Plaza, the corridor's tallest, measures 112 m; one Clayton footprint is tagged 175.
const ST_LOUIS_TALLEST_TAG_METERS = 130;
/** Over the tower of Camden's City Hall, its tallest building at 113 m. */
export const CAMDEN_TALLEST_METERS = 120;

// The areas whose footprints are measured off the LiDAR, by name.
export const FOOTPRINT_AREAS = {
  "east-bay": {
    label: "east bay",
    footprints: fetchEastBayFootprints,
    command: "build-east-bay-heights",
  },
  "stl-city": {
    label: "st. louis city",
    footprints: stLouisCityFootprints,
    command: "build-stl-heights",
  },
  "stl-county": {
    label: "st. louis county",
    footprints: () => stLouisPart("county"),
    command: "build-stl-heights",
    tallestMeters: ST_LOUIS_TALLEST_TAG_METERS,
  },
  "east-st-louis": {
    label: "east st. louis",
    footprints: () => stLouisPart("eastStLouis"),
    command: "build-stl-heights",
    tallestMeters: ST_LOUIS_TALLEST_TAG_METERS,
  },
  camden: {
    label: "camden",
    footprints: camdenFootprints,
    command: "build-camden-heights",
    tallestMeters: CAMDEN_TALLEST_METERS,
  },
} satisfies Record<string, FootprintArea>;

// A footprint area's name.
export type AreaName = keyof typeof FOOTPRINT_AREAS;

// Where an area's footprints are written for the tiler to measure.
export function footprintsFile(area: AreaName): string {
  return join(BUILD_DIR, `${area}-footprints.geojson`);
}

// Where the tiler writes an area's height readings.
export function readingsFile(area: AreaName): string {
  return join(BUILD_DIR, `${area}-heights.json`);
}

// One feature per part, so a reading comes back on the index it was asked for.
export async function writeFootprints(
  path: string,
  footprints: readonly Footprint[],
): Promise<void> {
  const features = footprints.map((footprint) => ({
    type: "Feature",
    properties: {
      name: footprint.name,
      height: footprint.heightMeters,
      surveyed: footprint.surveyed,
    },
    geometry: {
      type: "Polygon",
      coordinates: footprint.polygon.map((ring) =>
        ring.map(({ lat, lng }) => [lng, lat]),
      ),
    },
  }));
  await writeFile(
    path,
    JSON.stringify({ type: "FeatureCollection", features }),
  );
}

// An area's buildings with their heights, and how many of those were measured.
export interface Merged {
  buildings: HeightedBuilding[];
  measured: number;
  published: number;
  patched: number;
  dropped: number;
}

// Measurement wins; only an OSM tag can override it. A footprint with neither is a tiny shed.
export function merge(
  footprints: readonly Footprint[],
  readings: readonly Reading[],
  tallestMeters = Number.POSITIVE_INFINITY,
): Merged {
  const measured = new Map(
    readings.map((reading) => [reading.feature, reading]),
  );
  const merged: Merged = {
    buildings: [],
    measured: 0,
    published: 0,
    patched: 0,
    dropped: 0,
  };
  for (const [index, footprint] of footprints.entries()) {
    const reading = measured.get(index);
    const roof = reading?.roofMeters ?? 0;
    const published = footprint.heightMeters ?? 0;
    if (roof > 0) {
      merged.measured += 1;
    }
    if (published > 0) {
      merged.published += 1;
    }
    let heightMeters = roof;
    if (roof <= 0) {
      heightMeters = published;
    } else if (
      published > 0 &&
      published <= tallestMeters &&
      footprint.surveyed &&
      roof < OSM_PATCH_RATIO * published
    ) {
      heightMeters = published;
      merged.patched += 1;
    }
    if (heightMeters > 0) {
      merged.buildings.push({
        polygon: footprint.polygon,
        heightMeters,
        baseElevationMeters: reading?.baseMeters ?? 0,
      });
    } else {
      merged.dropped += 1;
    }
  }
  return merged;
}

// A missing file is a build run out of order; separate so a caller checks before fetching.
export async function readHeights(area: AreaName): Promise<Reading[]> {
  const path = readingsFile(area);
  const readings = await readFile(path, "utf-8").catch(() => {
    throw new Error(
      `${path} is not there; run \`bun run ${FOOTPRINT_AREAS[area].command}\` first`,
    );
  });
  return JSON.parse(readings) as Reading[];
}

// An area's footprints joined to the readings the tiler took of them.
export async function fetchAreaBuildings(
  area: AreaName,
  readings: readonly Reading[],
): Promise<HeightedBuilding[]> {
  const {
    label,
    footprints: fetchFootprints,
    tallestMeters,
  }: FootprintArea = FOOTPRINT_AREAS[area];
  const footprints = await fetchFootprints();
  const merged = merge(footprints, readings, tallestMeters);
  const share = (count: number) =>
    `${((100 * count) / Math.max(1, footprints.length)).toFixed(1)}%`;
  console.error(
    `${label}: ${merged.buildings.length} of ${footprints.length} footprints kept — ${merged.measured} measured (${share(merged.measured)}), ${merged.published} published by Overture (${share(merged.published)}), ${merged.patched} patched by an OSM tag, ${merged.dropped} dropped`,
  );
  return merged.buildings;
}

if (import.meta.main) {
  const area = (process.argv[2] ?? "east-bay") as AreaName;
  if (!(area in FOOTPRINT_AREAS)) {
    throw new Error(
      `no area named ${area}; ${Object.keys(FOOTPRINT_AREAS)} exist`,
    );
  }
  const { label, footprints: fetchFootprints } = FOOTPRINT_AREAS[area];
  const footprints = await fetchFootprints();
  const path = footprintsFile(area);
  await writeFootprints(path, footprints);
  const withHeight = footprints.filter(
    (footprint) => (footprint.heightMeters ?? 0) > 0,
  );
  const surveyed = withHeight.filter((footprint) => footprint.surveyed);
  console.error(
    `${label}: ${footprints.length} footprints, ${withHeight.length} with a published height (${((100 * withHeight.length) / footprints.length).toFixed(1)}%), ${surveyed.length} of those surveyed; wrote ${path}`,
  );
}
