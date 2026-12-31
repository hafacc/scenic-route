import { readFile } from "node:fs/promises";
import { fetchEastBayLand } from "./alameda";
import { cachedFile } from "./cache";
import { forwardTmerc, inverseTmerc } from "./canopy-raster";
import { boxOf } from "./geometry";
import { fetchBytes, fetchJson } from "./http";
import { buildLandTest } from "./land-filter";
import {
  ALAMEDA_LIDAR,
  DEM_SQUARE_METERS,
  demSquareName,
  demSquaresOf,
  fetchDemTiles,
  type LidarWindow,
  PROJECTIONS,
} from "./lidar";
import type { Polygon } from "./overpass";
import { fetchPhlLand } from "./phl-land";
import { fetchStlLand } from "./stl";

const MAX_ATTEMPTS = 4;
const PROGRESS_TILES = 50;
const FETCH_WORKERS = 8;

export interface ElevationRaster {
  paths: string[];
  attribution: string;
  sourceUrl: string;
  band: number;
  // The tiler's projection name: a GeoTIFF names its CRS only by EPSG code.
  crs: string;
}

// Five-band float32 COGs (DTM, DSM, CHM, slope, aspect) on EPSG:7131, a transverse Mercator.
const WERK_COLLECTION =
  "https://nationaldataplatform.org/stac/collections/nasa-werk-dem-ca-sanfrancisco-1-b23";
const WERK_ATTRIBUTION = "Elevation © USGS 3DEP / NASA WERK (CC0)";
const DTM_BAND = 0;
// DSM minus DTM, not canopy (buildings read too), so only read within measured-canopy polygons.
export const SF_CANOPY_BAND = 2;

interface StacItem {
  id: string;
  assets?: Record<string, { href?: string }>;
}

interface StacPage {
  features?: StacItem[];
  links?: { rel?: string; href?: string }[];
}

// Also stops on an empty page, which would otherwise loop on the same `next` href forever.
async function tileHrefs(): Promise<string[]> {
  const hrefs: string[] = [];
  let url: string | null = `${WERK_COLLECTION}/items?limit=500`;
  while (url) {
    const page: StacPage = await fetchJson<StacPage>(url, {
      attempts: MAX_ATTEMPTS,
    });
    const features = page.features ?? [];
    for (const feature of features) {
      const href = feature.assets?.data?.href;
      if (href) {
        hrefs.push(href);
      }
    }
    const next = page.links?.find((link) => link.rel === "next")?.href;
    url = features.length > 0 && next ? next : null;
  }
  return hrefs;
}

// One cache entry per tile, so an interrupted run keeps what it already fetched.
async function fetchTiles(prefix: string, hrefs: string[]): Promise<string[]> {
  const paths: string[] = new Array(hrefs.length);
  let next = 0;
  let done = 0;
  const worker = async (): Promise<void> => {
    while (next < hrefs.length) {
      const index = next++;
      const href = hrefs[index];
      const name = href.slice(href.lastIndexOf("/") + 1);
      paths[index] = await cachedFile(`${prefix}-${name}`, href, () =>
        fetchBytes(href, { attempts: MAX_ATTEMPTS }),
      );
      done += 1;
      if (done % PROGRESS_TILES === 0 || done === hrefs.length) {
        console.error(`  elevation: ${done}/${hrefs.length} tiles`);
      }
    }
  };
  await Promise.all(
    Array.from({ length: Math.min(FETCH_WORKERS, hrefs.length) }, worker),
  );
  return paths;
}

export const SF_ELEVATION: () => Promise<ElevationRaster> = async () => {
  const hrefs = await tileHrefs();
  if (hrefs.length === 0) {
    throw new Error("the 3DEP collection listed no tiles");
  }
  console.error(`  elevation: ${hrefs.length} tiles in the 3DEP collection`);
  return {
    paths: await fetchTiles("werk", hrefs),
    attribution: WERK_ATTRIBUTION,
    sourceUrl: WERK_COLLECTION,
    band: DTM_BAND,
    crs: "sf-cs13",
  };
};

// Fetched via scripts/lidar.ts, which caches the same 1.57 GB of tiles for roof heights.
// S3 rather than the `rockyweb.usgs.gov` mirror, which is an order of magnitude slower.
const ALAMEDA_ATTRIBUTION = "Elevation © USGS 3DEP (public domain)";
const ALAMEDA_SOURCE_URL =
  "https://prd-tnm.s3.amazonaws.com/StagedProducts/Elevation/1m/Projects/CA_AlamedaCounty_2021_B21/";

// A staged 1 m DEM project and the projection its tiles are named on.
interface StagedDem {
  demProject: string;
  crs: keyof typeof PROJECTIONS;
  squares?: readonly string[]; // the only ones wanted of it
}

function demSquareOf(dem: StagedDem, lng: number, lat: number): string {
  const { x, y } = forwardTmerc(PROJECTIONS[dem.crs], lng, lat);
  return demSquareName(
    Math.floor(x / DEM_SQUARE_METERS),
    Math.floor(y / DEM_SQUARE_METERS),
  );
}

// A missing tile reads downstream as flat ground. Centers catch squares with no polygon vertex.
function landSquares(
  dem: StagedDem,
  land: readonly Polygon[],
  box: LidarWindow,
): Set<string> {
  const squares = new Set<string>();
  for (const polygon of land) {
    for (const ring of polygon) {
      for (const { lat, lng } of ring) {
        squares.add(demSquareOf(dem, lng, lat));
      }
    }
  }
  const onLand = buildLandTest(land);
  const projection = PROJECTIONS[dem.crs];
  for (const { squareX, squareY, name } of demSquaresOf(box, dem.crs)) {
    const center = inverseTmerc(
      projection,
      (squareX + 0.5) * DEM_SQUARE_METERS,
      (squareY + 0.5) * DEM_SQUARE_METERS,
    );
    if (onLand(center)) {
      squares.add(name);
    }
  }
  return squares;
}

export const EAST_BAY_ELEVATION: () => Promise<ElevationRaster> = async () => {
  const land = await fetchEastBayLand();
  const box = boxOf(land);
  const { paths, missing } = await fetchDemTiles(ALAMEDA_LIDAR, box);
  const wanted = landSquares(ALAMEDA_LIDAR, land, box);
  const absent = missing.filter((square) => wanted.has(square));
  if (absent.length > 0) {
    throw new Error(
      `${ALAMEDA_LIDAR.demProject} stages no ground for ${absent.join(", ")}, which the East Bay has land in`,
    );
  }
  console.error(
    `  elevation: ${paths.length} tiles in ${ALAMEDA_LIDAR.demProject}, covering the ${wanted.size} squares the land falls in`,
  );
  return {
    paths,
    attribution: ALAMEDA_ATTRIBUTION,
    sourceUrl: ALAMEDA_SOURCE_URL,
    band: DTM_BAND,
    crs: ALAMEDA_LIDAR.crs,
  };
};

const STAGED_ATTRIBUTION = "Elevation © USGS 3DEP (public domain)";
// The Illinois project stages its west edge on zone 15 too, so both mosaics share one projection.
// Missouri first, so it wins the overlap.
const STL_DEMS: readonly StagedDem[] = [
  { demProject: "MO_SaintLouis_2017", crs: "utm15n" },
  { demProject: "IL_HicksDome_FluorsparDistrict_2019_D19", crs: "utm15n" },
];
const PHL_DEMS: readonly StagedDem[] = [
  { demProject: "PA_17County_D24", crs: "utm18n" },
  // Camden, where the Pennsylvania flight runs out.
  {
    demProject: "DE_DelawareValley_HD_2015",
    crs: "utm18n",
    squares: ["x48y442", "x48y443", "x49y442", "x49y443"],
  },
];

function stagedSourceUrl(dem: StagedDem): string {
  return `https://prd-tnm.s3.amazonaws.com/StagedProducts/Elevation/1m/Projects/${dem.demProject}/`;
}

// Only squares holding land are fetched: each tile is a few hundred MB. The projects share a projection.
async function stagedElevation(
  place: string,
  dems: readonly StagedDem[],
  land: Polygon[],
): Promise<ElevationRaster[]> {
  const box = boxOf(land);
  const wanted = landSquares(dems[0], land, box);
  const covered = new Set<string>();
  const mosaics: ElevationRaster[] = [];
  for (const dem of dems) {
    const asked =
      dem.squares === undefined
        ? wanted
        : new Set(dem.squares.filter((square) => wanted.has(square)));
    const { paths, missing } = await fetchDemTiles(dem, box, asked);
    for (const square of asked) {
      if (!missing.includes(square)) {
        covered.add(square);
      }
    }
    console.error(
      `  elevation: ${paths.length} tiles in ${dem.demProject} of the ${wanted.size} squares the land falls in`,
    );
    mosaics.push({
      paths,
      attribution: STAGED_ATTRIBUTION,
      sourceUrl: stagedSourceUrl(dem),
      band: DTM_BAND,
      crs: dem.crs,
    });
  }
  const absent = [...wanted].filter((square) => !covered.has(square));
  if (absent.length > 0) {
    throw new Error(
      `no staged DEM has ground for ${absent.join(", ")}, which ${place} has land in`,
    );
  }
  return mosaics;
}

// Where surveys overlap, the first wins. No mosaic means flat ground and a grayed-out hill weight.
const ELEVATION_BY_CITY: Record<string, () => Promise<ElevationRaster[]>> = {
  sf: async () => [await SF_ELEVATION(), await EAST_BAY_ELEVATION()],
  stl: async () => stagedElevation("St. Louis", STL_DEMS, await fetchStlLand()),
  phl: async () =>
    stagedElevation("Philadelphia", PHL_DEMS, await fetchPhlLand()),
};

export async function fetchElevationMosaics(
  cityId: string,
): Promise<ElevationRaster[]> {
  return (await ELEVATION_BY_CITY[cityId]?.()) ?? [];
}

if (import.meta.main) {
  const cityId = process.argv[2] ?? "sf";
  const mosaics = await fetchElevationMosaics(cityId);
  if (mosaics.length === 0) {
    console.error(`${cityId}: no elevation source`);
  }
  for (const mosaic of mosaics) {
    let bytes = 0;
    for (const path of mosaic.paths) {
      bytes += (await readFile(path)).byteLength;
    }
    console.error(
      `${cityId}: ${mosaic.crs}: ${mosaic.paths.length} tiles, ${(bytes / 1e9).toFixed(2)} GB cached`,
    );
  }
}
