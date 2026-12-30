// The Alameda flight has no DSM or building class, so the tiler builds a surface from the points.
// EPT levels are unbiased subsamples, so truncating the walk only lowers resolution.
// EPT node keys never change contents, so every node is cached for good.

import { mkdir, stat, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { cached, cachedFile } from "./cache";
import {
  forwardTmerc,
  type Tmerc,
  UTM_10N,
  UTM_15N,
  UTM_18N,
} from "./canopy-raster";
import { fetchBytes, fetchJson } from "./http";
import { buildLandTest } from "./land-filter";
import { fetchPhlOutlines, insideAdded } from "./phl-land";
import type { Coord } from "./socrata";
import { fetchStlOutlines } from "./stl";

const MAX_ATTEMPTS = 4;
const NODE_WORKERS = 16;
// Hierarchy pages read at once while the walk fans out.
const PAGE_WORKERS = 8;
// Each staged DEM tile is ~160 MB, so a few at a time.
const DEM_WORKERS = 4;
// `x56y419` is the 10 km square east of 560 km and south of 4 190 km.
export const DEM_SQUARE_METERS = 10_000;
const PROGRESS_NODES = 25;

// EPT bounds are in web mercator even when the points were flown on a UTM grid.
const EARTH_RADIUS_METERS = 6_378_137.0;
const MERCATOR_HALF_WIDTH_METERS = 20_037_508.342_789_244;

// At 37.8 N a 3857 meter is 21% off a true one, a whole octree level.
function mercatorScale(lat: number): number {
  return 1 / Math.cos((lat * Math.PI) / 180);
}

function mercator(lng: number, lat: number): [number, number] {
  const x = (lng * MERCATOR_HALF_WIDTH_METERS) / 180;
  const y =
    Math.log(Math.tan(Math.PI / 4 + (lat * Math.PI) / 360)) *
    EARTH_RADIUS_METERS;
  return [x, y];
}

function degrees(x: number, y: number): [number, number] {
  const lng = (x * 180) / MERCATOR_HALF_WIDTH_METERS;
  const lat =
    ((2 * Math.atan(Math.exp(y / EARTH_RADIUS_METERS)) - Math.PI / 2) * 180) /
    Math.PI;
  return [lng, lat];
}

// Keyed by the names crates/tiler/src/heights.rs resolves; needed to name the DEM tiles to fetch.
export const PROJECTIONS = {
  utm10n: UTM_10N,
  utm15n: UTM_15N,
  utm18n: UTM_18N,
} satisfies Record<string, Tmerc>;

export interface LidarWindow {
  west: number;
  south: number;
  east: number;
  north: number;
}

export interface LidarSource {
  // Unioned: the cubes overlap on paper but the coverage doesn't.
  eptRoots: string[];
  demProject: string; // the staged 1 m bare-earth DEM
  crs: keyof typeof PROJECTIONS;
  // The classes a roof return is filed under.
  surfaceClasses: number[];
  attribution: string;
  sourceUrl: string;
}

// True meters. A level finer costs 3.8x the bytes and moves building heights only 0.74 m (MAE).
export const NODE_SPACING_METERS = 1.83;

// Public domain.
export const ALAMEDA_LIDAR: LidarSource = {
  eptRoots: [1, 2, 3].map(
    (subproject) =>
      `https://s3-us-west-2.amazonaws.com/usgs-lidar-public/CA_AlamedaCo_${subproject}_2021`,
  ),
  demProject: "CA_AlamedaCounty_2021_B21",
  crs: "utm10n",
  // The flight has no building or vegetation class: everything above ground is unclassified.
  surfaceClasses: [1],
  attribution: "Elevation © USGS 3DEP",
  sourceUrl:
    "https://www.usgs.gov/3d-elevation-program/3dep-lidar-point-cloud-ca-alamedacounty-2021-b21",
};

// Downtown Oakland, the window every number in the method was measured over.
export const OAKLAND_TEST_WINDOW: LidarWindow = {
  west: -122.27,
  south: 37.805,
  east: -122.258,
  north: 37.813,
};

// The seven municipalities' outlines plus a margin; fixed so the cache keys are stable across runs.
export const EAST_BAY_WINDOW: LidarWindow = {
  west: -122.376,
  south: 37.628,
  east: -122.112,
  north: 37.909,
};

// Public domain. A leaf-off flight, which reads roofs as well as any.
export const ST_LOUIS_LIDAR: LidarSource = {
  eptRoots: [
    "https://s3-us-west-2.amazonaws.com/usgs-lidar-public/USGS_LPC_MO_StLouis_2017_LAS_2018",
  ],
  demProject: "MO_SaintLouis_2017",
  crs: "utm15n",
  surfaceClasses: [1],
  attribution: "Elevation © USGS 3DEP",
  sourceUrl:
    "https://s3-us-west-2.amazonaws.com/usgs-lidar-public/USGS_LPC_MO_StLouis_2017_LAS_2018/ept.json",
};

// Public domain; its DEM is staged on zone 15 along this west edge. EPT's z is meters despite the
// delivery's feet: its ground returns sit on the DEM within 0.2 m.
export const EAST_ST_LOUIS_LIDAR: LidarSource = {
  eptRoots: [
    "https://s3-us-west-2.amazonaws.com/usgs-lidar-public/IL_HicksDome_FluorsparDist_3_2019",
  ],
  demProject: "IL_HicksDome_FluorsparDistrict_2019_D19",
  crs: "utm15n",
  // No building class: roofs land in vegetation classes 3-5 too, and read 3 m low on class 1 alone.
  surfaceClasses: [1, 3, 4, 5],
  attribution: "Elevation © USGS 3DEP",
  sourceUrl:
    "https://s3-us-west-2.amazonaws.com/usgs-lidar-public/IL_HicksDome_FluorsparDist_3_2019/ept.json",
};

// The independent city, with a margin.
export const ST_LOUIS_CITY_WINDOW: LidarWindow = {
  west: -90.322,
  south: 38.531,
  east: -90.165,
  north: 38.776,
};

// The county corridor's municipalities, west of the city.
export const ST_LOUIS_COUNTY_WINDOW: LidarWindow = {
  west: -90.456,
  south: 38.546,
  east: -90.277,
  north: 38.704,
};

// East St. Louis, with a margin.
export const EAST_ST_LOUIS_WINDOW: LidarWindow = {
  west: -90.185,
  south: 38.577,
  east: -90.04,
  north: 38.644,
};

// Public domain. Its classes are ASPRS's, with roofs left unclassified.
export const DELAWARE_VALLEY_LIDAR: LidarSource = {
  eptRoots: [
    "https://s3-us-west-2.amazonaws.com/usgs-lidar-public/USGS_LPC_DE_DelawareValley_HD_2015_LAS_2017",
  ],
  demProject: "DE_DelawareValley_HD_2015",
  crs: "utm18n",
  surfaceClasses: [1],
  attribution: "Elevation © USGS 3DEP",
  sourceUrl:
    "https://s3-us-west-2.amazonaws.com/usgs-lidar-public/USGS_LPC_DE_DelawareValley_HD_2015_LAS_2017/ept.json",
};

// Camden, with a margin.
export const CAMDEN_WINDOW: LidarWindow = {
  west: -75.138,
  south: 39.897,
  east: -75.065,
  north: 39.971,
};

const DOWNTOWN_CAMDEN_WINDOW: LidarWindow = {
  west: -75.128,
  south: 39.942,
  east: -75.118,
  north: 39.949,
};

// Small windows to check a flight's classes and vertical unit before a whole walk.
const DOWNTOWN_CLAYTON_WINDOW: LidarWindow = {
  west: -90.34,
  south: 38.645,
  east: -90.33,
  north: 38.652,
};
const DOWNTOWN_EAST_ST_LOUIS_WINDOW: LidarWindow = {
  west: -90.165,
  south: 38.622,
  east: -90.155,
  north: 38.63,
};

interface EptIndex {
  bounds: [number, number, number, number, number, number];
  span: number;
  dataType: string;
}

// Node key -> point count; -1 means the subtree hangs off its own page.
type Hierarchy = Record<string, number>;

export interface EptNode {
  root: string;
  key: string; // depth-x-y-z
  depth: number;
  points: number;
  // Exact, since a cube is axis-aligned in web mercator.
  bounds: LidarWindow;
}

// Runs `task`s at most `limit` at a time, in the order they ask.
function limiter(
  limit: number,
): <Value>(task: () => Promise<Value>) => Promise<Value> {
  let running = 0;
  const waiting: (() => void)[] = [];
  return async (task) => {
    if (running < limit) {
      running += 1;
    } else {
      // A finishing task hands its slot straight over, so the count never overshoots.
      await new Promise<void>((resolve) => waiting.push(resolve));
    }
    try {
      return await task();
    } finally {
      const next = waiting.shift();
      if (next === undefined) {
        running -= 1;
      } else {
        next();
      }
    }
  };
}

// The walk's nodes, and the bounds of those it stopped at, which between them cover what it kept.
export interface EptWalk {
  nodes: EptNode[];
  leaves: LidarWindow[];
}

// Each level subsamples the whole cube, so the nodes on the way down are kept too.
async function walkNodes(
  root: string,
  window: LidarWindow,
  spacingMeters: number,
  keep: ((bounds: LidarWindow) => boolean) | undefined,
): Promise<EptWalk> {
  const index = await cached(
    `ept-index-${root.slice(root.lastIndexOf("/") + 1)}`,
    root,
    () => fetchJson<EptIndex>(`${root}/ept.json`, { attempts: MAX_ATTEMPTS }),
  );
  if (index.dataType !== "laszip") {
    throw new Error(`${root}: ${index.dataType} points, not laszip`);
  }
  const [cubeX, cubeY, , cubeMaxX] = index.bounds;
  const cubeEdge = cubeMaxX - cubeX;
  const [minX, minY] = mercator(window.west, window.south);
  const [maxX, maxY] = mercator(window.east, window.north);
  const spacing =
    spacingMeters * mercatorScale((window.south + window.north) / 2);

  const limited = limiter(PAGE_WORKERS);
  const pages = new Map<string, Promise<Hierarchy>>();
  const page = (key: string): Promise<Hierarchy> => {
    const held = pages.get(key);
    if (held) {
      return held;
    }
    const url = `${root}/ept-hierarchy/${key}.json`;
    const fetched = limited(() =>
      cached(`ept-hierarchy-${key}`, url, () =>
        fetchJson<Hierarchy>(url, { attempts: MAX_ATTEMPTS }),
      ),
    );
    pages.set(key, fetched);
    return fetched;
  };

  // In the order a depth-first walk lists them, children concatenated by key.
  const visit = async (key: string, hierarchy: Hierarchy): Promise<EptWalk> => {
    const none: EptWalk = { nodes: [], leaves: [] };
    const [depth, x, y, z] = key.split("-").map(Number);
    const edge = cubeEdge / 2 ** depth;
    const nodeX = cubeX + x * edge;
    const nodeY = cubeY + y * edge;
    if (
      nodeX >= maxX ||
      nodeX + edge <= minX ||
      nodeY >= maxY ||
      nodeY + edge <= minY
    ) {
      return none;
    }
    const listed = hierarchy[key];
    if (listed === undefined) {
      return none;
    }
    const [west, south] = degrees(nodeX, nodeY);
    const [east, north] = degrees(nodeX + edge, nodeY + edge);
    const bounds = { west, south, east, north };
    if (keep && !keep(bounds)) {
      return none;
    }
    // The subtree's own page's first entry is this node's count.
    const table = listed === -1 ? await page(key) : hierarchy;
    const points = listed === -1 ? table[key] : listed;
    const node: EptNode = { root, key, depth, points, bounds };
    if (edge / index.span <= spacing) {
      return { nodes: [node], leaves: [bounds] };
    }
    const children: string[] = [];
    for (const stepZ of [0, 1]) {
      for (const stepY of [0, 1]) {
        for (const stepX of [0, 1]) {
          children.push(
            `${depth + 1}-${2 * x + stepX}-${2 * y + stepY}-${2 * z + stepZ}`,
          );
        }
      }
    }
    const below = await Promise.all(
      children.map((child) => visit(child, table)),
    );
    const nodes = [node, ...below.flatMap((walk) => walk.nodes)];
    const leaves = below.flatMap((walk) => walk.leaves);
    return { nodes, leaves: leaves.length > 0 ? leaves : [bounds] };
  };
  return await visit("0-0-0-0", await page("0-0-0-0"));
}

// Never deduped: the per-cell maximum downstream is idempotent under a duplicate return.
export async function eptNodes(
  source: LidarSource,
  window: LidarWindow,
  spacingMeters: number,
  keep?: (bounds: LidarWindow) => boolean,
): Promise<EptWalk> {
  const walked = await Promise.all(
    source.eptRoots.map((root) => walkNodes(root, window, spacingMeters, keep)),
  );
  return {
    nodes: walked.flatMap((walk) => walk.nodes),
    leaves: walked.flatMap((walk) => walk.leaves),
  };
}

// The staged squares under the walk's leaves, clipped to the window: no other square holds a point.
export function leafSquares(
  leaves: readonly LidarWindow[],
  window: LidarWindow,
  crs: keyof typeof PROJECTIONS,
): Set<string> {
  const squares = new Set<string>();
  for (const leaf of leaves) {
    const clipped = {
      west: Math.max(leaf.west, window.west),
      south: Math.max(leaf.south, window.south),
      east: Math.min(leaf.east, window.east),
      north: Math.min(leaf.north, window.north),
    };
    if (clipped.west < clipped.east && clipped.south < clipped.north) {
      for (const { name } of demSquaresOf(clipped, crs)) {
        squares.add(name);
      }
    }
  }
  return squares;
}

async function fetchNodes(nodes: EptNode[]): Promise<string[]> {
  const paths: string[] = new Array(nodes.length);
  let next = 0;
  let done = 0;
  const worker = async (): Promise<void> => {
    while (next < nodes.length) {
      const index = next++;
      const { root, key } = nodes[index];
      const url = `${root}/ept-data/${key}.laz`;
      const dataset = root.slice(root.lastIndexOf("/") + 1);
      paths[index] = await cachedFile(`ept-${dataset}-${key}`, url, () =>
        fetchBytes(url, { attempts: MAX_ATTEMPTS }),
      );
      done += 1;
      if (done % PROGRESS_NODES === 0 || done === nodes.length) {
        console.error(`  lidar: ${done}/${nodes.length} point-cloud nodes`);
      }
    }
  };
  await Promise.all(
    Array.from({ length: Math.min(NODE_WORKERS, nodes.length) }, worker),
  );
  return paths;
}

export interface DemSquare {
  squareX: number;
  squareY: number;
  name: string;
}

// Named for its north edge, so the row from 4 180 to 4 190 km is y419.
export function demSquareName(squareX: number, squareY: number): string {
  return `x${squareX}y${squareY + 1}`;
}

// Edge midpoints too: grid convergence rotates the window, so its widest point is on an edge.
export function demSquaresOf(
  window: LidarWindow,
  crs: keyof typeof PROJECTIONS,
): DemSquare[] {
  const projection = PROJECTIONS[crs];
  const lngs = [window.west, (window.west + window.east) / 2, window.east];
  const lats = [window.south, (window.south + window.north) / 2, window.north];
  let minX = Number.POSITIVE_INFINITY;
  let maxX = Number.NEGATIVE_INFINITY;
  let minY = Number.POSITIVE_INFINITY;
  let maxY = Number.NEGATIVE_INFINITY;
  for (const lng of lngs) {
    for (const lat of lats) {
      const { x, y } = forwardTmerc(projection, lng, lat);
      minX = Math.min(minX, x);
      maxX = Math.max(maxX, x);
      minY = Math.min(minY, y);
      maxY = Math.max(maxY, y);
    }
  }
  const squares: DemSquare[] = [];
  for (
    let squareX = Math.floor(minX / DEM_SQUARE_METERS);
    squareX <= Math.floor(maxX / DEM_SQUARE_METERS);
    squareX++
  ) {
    for (
      let squareY = Math.floor(minY / DEM_SQUARE_METERS);
      squareY <= Math.floor(maxY / DEM_SQUARE_METERS);
      squareY++
    ) {
      squares.push({ squareX, squareY, name: demSquareName(squareX, squareY) });
    }
  }
  return squares;
}

// Unstaged bay squares are reported, not thrown on; the tiler fills them from ground returns.
// `wanted`, when given, narrows the window's squares to those named.
export async function fetchDemTiles(
  source: Pick<LidarSource, "demProject" | "crs">,
  window: LidarWindow,
  wanted?: ReadonlySet<string>,
): Promise<{ paths: string[]; missing: string[] }> {
  // The S3 mirror: rockyweb serves the same bytes at under a megabyte a second.
  const listUrl = `https://prd-tnm.s3.amazonaws.com/StagedProducts/Elevation/1m/Projects/${source.demProject}/0_file_download_links.txt`;
  const links = await cached(
    `dem-links-${source.demProject}`,
    listUrl,
    async () => new TextDecoder().decode(await fetchBytes(listUrl)),
  );
  const staged = new Map<string, string>();
  for (const line of links.split("\n")) {
    const url = line.trim();
    const tile = /_(x\d+y\d+)_/.exec(url)?.[1];
    if (url && tile) {
      staged.set(tile, url);
    }
  }
  const missing: string[] = [];
  const squares = demSquaresOf(window, source.crs).filter(
    ({ name }) => wanted === undefined || wanted.has(name),
  );
  const fetches: { tile: string; url: string }[] = [];
  for (const { name: tile } of squares) {
    const url = staged.get(tile);
    if (url) {
      fetches.push({ tile, url });
    } else {
      missing.push(tile);
    }
  }
  const paths: string[] = new Array(fetches.length);
  let next = 0;
  const worker = async (): Promise<void> => {
    while (next < fetches.length) {
      const index = next++;
      const { tile, url } = fetches[index];
      console.error(`  lidar: ground tile ${tile}`);
      paths[index] = await cachedFile(
        `dem-${source.demProject}-${tile}`,
        url,
        () => fetchBytes(url, { attempts: MAX_ATTEMPTS }),
      );
    }
  };
  await Promise.all(
    Array.from({ length: Math.min(DEM_WORKERS, fetches.length) }, worker),
  );
  console.error(
    `  lidar: ${paths.length} of ${squares.length} ground squares staged${
      missing.length > 0 ? `; ${missing.join(", ")} filled from the cloud` : ""
    }`,
  );
  return { paths, missing };
}

export interface NdsmNode extends LidarWindow {
  path: string;
}

// JSON rather than argv: a city's walk runs to thousands of nodes.
export interface NdsmParams {
  nodes: NdsmNode[];
  dem: string[];
  crs: string;
  surfaceClasses: number[];
  window: LidarWindow;
  out: string; // mosaics, one 500 m tile at a time
  footprints?: string;
  heights?: string;
}

export async function fetchLidar(
  source: LidarSource,
  window: LidarWindow,
  spacingMeters: number,
  keep?: (bounds: LidarWindow) => boolean,
): Promise<{ nodes: NdsmNode[]; dem: string[] }> {
  const { nodes: walked, leaves } = await eptNodes(
    source,
    window,
    spacingMeters,
    keep,
  );
  describe(walked);
  const paths = await fetchNodes(walked);
  const { paths: dem } = await fetchDemTiles(
    source,
    window,
    leafSquares(leaves, window, source.crs),
  );
  return {
    nodes: walked.map((node, index) => ({
      path: paths[index],
      ...node.bounds,
    })),
    dem,
  };
}

function describe(nodes: EptNode[]): void {
  const depths = new Map<number, { nodes: number; points: number }>();
  for (const node of nodes) {
    const tally = depths.get(node.depth) ?? { nodes: 0, points: 0 };
    tally.nodes += 1;
    tally.points += node.points;
    depths.set(node.depth, tally);
  }
  let points = 0;
  for (const depth of [...depths.keys()].sort((left, right) => left - right)) {
    const tally = depths.get(depth) ?? { nodes: 0, points: 0 };
    points += tally.points;
    console.error(
      `  lidar: depth ${depth}: ${tally.nodes} nodes, ${tally.points.toLocaleString()} points`,
    );
  }
  console.error(
    `  lidar: ${nodes.length} nodes, ${points.toLocaleString()} points in the window's octree`,
  );
}

// About 100 m: a node is kept if it touches a cell the area holds any of.
const AREA_CELL_DEGREES = 0.001;

// Corners and center per cell, then grown a cell, so a sliver narrower than a cell is still held.
export function areaKeep(
  window: LidarWindow,
  inside: (coord: Coord) => boolean,
): (bounds: LidarWindow) => boolean {
  const columns = Math.ceil((window.east - window.west) / AREA_CELL_DEGREES);
  const rows = Math.ceil((window.north - window.south) / AREA_CELL_DEGREES);
  const held = new Uint8Array(columns * rows);
  for (let row = 0; row < rows; row++) {
    for (let column = 0; column < columns; column++) {
      const lng = window.west + column * AREA_CELL_DEGREES;
      const lat = window.south + row * AREA_CELL_DEGREES;
      const samples = [
        [0, 0],
        [1, 0],
        [0, 1],
        [1, 1],
        [0.5, 0.5],
      ];
      if (
        samples.some(([across, up]) =>
          inside({
            lng: lng + across * AREA_CELL_DEGREES,
            lat: lat + up * AREA_CELL_DEGREES,
          }),
        )
      ) {
        for (let near = Math.max(0, row - 1); near <= row + 1; near++) {
          for (
            let beside = Math.max(0, column - 1);
            beside <= column + 1;
            beside++
          ) {
            if (near < rows && beside < columns) {
              held[near * columns + beside] = 1;
            }
          }
        }
      }
    }
  }
  return (bounds) => {
    const fromColumn = Math.max(
      0,
      Math.floor((bounds.west - window.west) / AREA_CELL_DEGREES),
    );
    const toColumn = Math.min(
      columns - 1,
      Math.floor((bounds.east - window.west) / AREA_CELL_DEGREES),
    );
    const fromRow = Math.max(
      0,
      Math.floor((bounds.south - window.south) / AREA_CELL_DEGREES),
    );
    const toRow = Math.min(
      rows - 1,
      Math.floor((bounds.north - window.south) / AREA_CELL_DEGREES),
    );
    for (let row = fromRow; row <= toRow; row++) {
      for (let column = fromColumn; column <= toColumn; column++) {
        if (held[row * columns + column] === 1) {
          return true;
        }
      }
    }
    return false;
  };
}

interface Area {
  source: LidarSource;
  window: LidarWindow;
  // Narrows the walk to the part of the window the footprints are measured in.
  inside?: () => Promise<(coord: Coord) => boolean>;
}

async function stlInside(
  part: "city" | "county" | "eastStLouis",
): Promise<(coord: Coord) => boolean> {
  const { land, city, eastStLouis } = await fetchStlOutlines();
  const onLand = buildLandTest(land);
  const inCity = buildLandTest(city);
  const inEastStLouis = buildLandTest(eastStLouis);
  if (part === "city") {
    return (coord) => onLand(coord) && inCity(coord);
  } else if (part === "county") {
    return (coord) => onLand(coord) && !inCity(coord) && !inEastStLouis(coord);
  } else {
    return (coord) => onLand(coord) && inEastStLouis(coord);
  }
}

export const AREAS: Record<string, Area> = {
  downtown: { source: ALAMEDA_LIDAR, window: OAKLAND_TEST_WINDOW },
  "east-bay": { source: ALAMEDA_LIDAR, window: EAST_BAY_WINDOW },
  clayton: { source: ST_LOUIS_LIDAR, window: DOWNTOWN_CLAYTON_WINDOW },
  "stl-city": {
    source: ST_LOUIS_LIDAR,
    window: ST_LOUIS_CITY_WINDOW,
    inside: () => stlInside("city"),
  },
  "stl-county": {
    source: ST_LOUIS_LIDAR,
    window: ST_LOUIS_COUNTY_WINDOW,
    inside: () => stlInside("county"),
  },
  "east-st-louis-downtown": {
    source: EAST_ST_LOUIS_LIDAR,
    window: DOWNTOWN_EAST_ST_LOUIS_WINDOW,
  },
  "east-st-louis": {
    source: EAST_ST_LOUIS_LIDAR,
    window: EAST_ST_LOUIS_WINDOW,
    inside: () => stlInside("eastStLouis"),
  },
  "camden-downtown": {
    source: DELAWARE_VALLEY_LIDAR,
    window: DOWNTOWN_CAMDEN_WINDOW,
  },
  camden: {
    source: DELAWARE_VALLEY_LIDAR,
    window: CAMDEN_WINDOW,
    inside: async () => {
      const { land } = await fetchPhlOutlines();
      const onLand = buildLandTest(land);
      const inCamden = await insideAdded("camden");
      return (coord) => onLand(coord) && inCamden(coord);
    },
  },
};

function argument(name: string): string | undefined {
  return process.argv
    .find((given) => given.startsWith(`--${name}=`))
    ?.slice(name.length + 3);
}

if (import.meta.main) {
  const spacing = Number(argument("spacing") ?? NODE_SPACING_METERS);
  const name = argument("window") ?? "downtown";
  const area = AREAS[name];
  if (!area) {
    throw new Error(`no area named ${name}; ${Object.keys(AREAS)} exist`);
  }
  const { source, window } = area;
  const started = performance.now();
  const keep = area.inside ? areaKeep(window, await area.inside()) : undefined;
  const { nodes, dem } = await fetchLidar(source, window, spacing, keep);
  const build = join(import.meta.dirname, "..", ".build");
  await mkdir(build, { recursive: true });
  const params: NdsmParams = {
    nodes,
    dem,
    crs: source.crs,
    surfaceClasses: source.surfaceClasses,
    window,
    out: join(build, `ndsm-${name}`),
    footprints: argument("footprints"),
    heights: argument("heights"),
  };
  await writeFile(join(build, `ndsm-${name}.json`), JSON.stringify(params));
  let bytes = 0;
  for (const node of nodes) {
    bytes += (await stat(node.path)).size;
  }
  console.error(
    `lidar: ${nodes.length} nodes at ${spacing} m spacing, ${(bytes / 1e9).toFixed(2)} GB, and ${dem.length} ground tiles cached in ${((performance.now() - started) / 1000).toFixed(0)}s`,
  );
}
