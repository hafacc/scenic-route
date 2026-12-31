// Philadelphia: the city's own ArcGIS layers, DVRPC's sidewalk lines and Meta's canopy heights.
// scripts/phl-suburbs.ts holds what Camden and Upper Darby have in their place.
// The city provides its data "as is" and states no reuse license; every publisher is credited in About.

import { createHash } from "node:crypto";
import { access, mkdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import { landCutter } from "./alcc";
import { fetchArcgis } from "./arcgis";
import {
  CACHE_DIR,
  cachedFile,
  readEntry,
  writeAtomic,
  writeEntry,
} from "./cache";
import {
  encodeFloatTiff,
  forwardTmerc,
  type Grid,
  polygonsOfMask,
  ringToCoords,
  UTM_18N,
} from "./canopy-raster";
import { boxOf, type HeightedBuilding } from "./geometry";
import { fetchBytes } from "./http";
import type { LandContext } from "./land";
import type { Polygon } from "./overpass";
import {
  CAMDEN_TALLEST_METERS,
  fetchAreaBuildings,
  readHeights,
} from "./overture-buildings";
import {
  type PackedPolygons,
  PolygonPacker,
  polygonCount,
} from "./packed-polygons";
import {
  fetchPhlOutlines,
  PHL_SERVICES,
  type PhlLand,
  phlLayer,
  phlPages,
} from "./phl-land";
import {
  drawSuburbCanopy,
  fetchSuburbStreets,
  fetchUpperDarbyBuildings,
  SUBURB_CANOPY_URL,
} from "./phl-suburbs";
import { projectX, projectY } from "./planar";
import {
  type SidedSegment,
  type Station,
  type Survey,
  stations,
} from "./sidewalks";
import type { Tree } from "./socrata";
import {
  appendLines,
  BLOCK,
  BLOCK_KEY_STRIDE,
  type BlockMapping,
  blockMapping,
  CANOPY_CLASSES,
  checkGrid,
  decodeTrace,
  describeTally,
  EDGE_TOLERANCE_METERS,
  EdgeIndex,
  edgeSurvey,
  emptyTally,
  encodeTrace,
  type GeoImage,
  landBlocks,
  lineStringsOf,
  MINIMUM_SQUARE_METERS,
  openImage,
  pointOf,
  polygonsOf,
  reportSurvey,
  SIMPLIFY_METERS,
  type StlCanopy,
  toPolygons,
  WEB_MERCATOR_EPSG,
} from "./stl";
import { genusOfLatinName } from "./stl-genus";
import {
  FLAG_STRUCTURE,
  ROAD_BRIDGE,
  ROAD_PATH,
  ROAD_STREET,
  type RoadType,
  type Segment,
} from "./streets";

/** The tree inventory's credit line. */
export const PHL_TREE_ATTRIBUTION =
  "Philadelphia Parks & Recreation tree inventory (2026)";
/** The tree inventory's page. */
export const PHL_TREE_SOURCE_URL =
  "https://opendataphilly.org/datasets/philadelphia-tree-inventory/";
/** The street layers' credit line. */
export const PHL_STREET_ATTRIBUTION =
  "City of Philadelphia street centerlines and curbs";
/** The street centerlines' page. */
export const PHL_STREET_SOURCE_URL =
  "https://opendataphilly.org/datasets/street-centerlines/";
/** The canopy polygons' credit line. */
export const PHL_CANOPY_ATTRIBUTION =
  "Tree canopy © City of Philadelphia and University of Vermont (2018 LiDAR)";
/** The canopy polygons' layer. */
export const PHL_CANOPY_SOURCE_URL = `${PHL_SERVICES}/TreeCanopyChange_2008_2018/FeatureServer/0`;

const MAX_ATTEMPTS = 5;
const FEET_TO_METERS = 0.3048;

interface StreetRow {
  seg_id?: number;
  stname?: string | null;
  class?: number;
}

const STREET_FLOOR = 41_000;
// The layer publishes no domain for `class`; each is read from its rows' names. Null is left out.
const CLASS_ROAD_TYPES: Readonly<Record<number, RoadType | null>> = {
  1: null, // expressways, and Roosevelt Boulevard's inner lanes: its outer ones are class 2
  2: ROAD_STREET, // arterials down to local streets
  3: ROAD_STREET,
  4: ROAD_STREET,
  5: ROAD_STREET,
  6: null, // driveways
  9: null, // ramps
  10: null,
  12: ROAD_PATH, // closed to traffic: trails, campus walks and the courts of row house estates
  13: ROAD_STREET, // lanes in new developments
  14: null, // the city boundary, and the far side's streets along it
  15: null, // walkway connectors
  18: null, // places that are no street
};

/** The road type a centerline class is routed as, or null for one left out; throws on a new class. */
export function roadTypeOfClass(
  streetClass: number,
  name: string,
): RoadType | null {
  const roadType = CLASS_ROAD_TYPES[streetClass];
  if (roadType === undefined) {
    throw new Error(
      `the city's centerlines carry a class ${streetClass} ("${name}"), which scripts/phl.ts has no reading of`,
    );
  }
  // "BENJAMIN FRANKLIN BRG"; the layer marks no other bridge.
  return roadType === ROAD_STREET && / BRG$/.test(name)
    ? ROAD_BRIDGE
    : roadType;
}

// Curb lines as pieces in scripts/planar.ts's frame, bucketed by grid cell.
const CURB_GRID_METERS = 20;
const CURB_FLOOR = 24_000;
// A curb nearer or farther than this from the centerline is not this street's.
const MIN_CURB_METERS = 1;
const MAX_CURB_METERS = 20;

/** The city's curb lines, indexed to measure a street's width between them. */
export class CurbIndex {
  private readonly cells = new Map<number, number[]>();
  private readonly coords: number[] = [];

  private static key(cellX: number, cellY: number): number {
    return cellX * 1_000_003 + cellY;
  }

  /** Add one curb piece, in planar meters. */
  add(fromX: number, fromY: number, toX: number, toY: number): void {
    const piece = this.coords.length / 4;
    this.coords.push(fromX, fromY, toX, toY);
    const cellOf = (meters: number): number =>
      Math.floor(meters / CURB_GRID_METERS);
    for (
      let cellX = cellOf(Math.min(fromX, toX));
      cellX <= cellOf(Math.max(fromX, toX));
      cellX++
    ) {
      for (
        let cellY = cellOf(Math.min(fromY, toY));
        cellY <= cellOf(Math.max(fromY, toY));
        cellY++
      ) {
        const key = CurbIndex.key(cellX, cellY);
        const cell = this.cells.get(key);
        if (cell === undefined) {
          this.cells.set(key, [piece]);
        } else {
          cell.push(piece);
        }
      }
    }
  }

  // Meters along the ray to the nearest curb; Infinity when none is within reach.
  private reach(x: number, y: number, rayX: number, rayY: number): number {
    const cellX = Math.floor(x / CURB_GRID_METERS);
    const cellY = Math.floor(y / CURB_GRID_METERS);
    let nearest = Number.POSITIVE_INFINITY;
    // The reach is one cell, so the ray ends inside the 3x3 block.
    for (let stepX = -1; stepX <= 1; stepX++) {
      for (let stepY = -1; stepY <= 1; stepY++) {
        for (const piece of this.cells.get(
          CurbIndex.key(cellX + stepX, cellY + stepY),
        ) ?? []) {
          const fromX = this.coords[piece * 4] - x;
          const fromY = this.coords[piece * 4 + 1] - y;
          const edgeX = this.coords[piece * 4 + 2] - x - fromX;
          const edgeY = this.coords[piece * 4 + 3] - y - fromY;
          const cross = rayX * edgeY - rayY * edgeX;
          if (cross === 0) {
            continue;
          }
          const distance = (fromX * edgeY - fromY * edgeX) / cross;
          const along = (fromX * rayY - fromY * rayX) / cross;
          if (distance >= 0 && along >= 0 && along <= 1) {
            nearest = Math.min(nearest, distance);
          }
        }
      }
    }
    return nearest;
  }

  /** Curb-to-curb feet across a station, or 0 when either side has no curb in reach. */
  widthFeet({ x, y, alongX, alongY }: Station): number {
    const left = this.reach(x, y, -alongY, alongX);
    const right = this.reach(x, y, alongY, -alongX);
    const within = (meters: number): boolean =>
      meters >= MIN_CURB_METERS && meters <= MAX_CURB_METERS;
    return within(left) && within(right)
      ? Math.round((left + right) / FEET_TO_METERS)
      : 0;
  }
}

async function fetchCurbs(): Promise<CurbIndex> {
  const index = new CurbIndex();
  for await (const page of phlPages<unknown>({
    cacheName: "phl-curbs",
    service: `${PHL_SERVICES}/Curbs/FeatureServer/0`,
    where: "1=1",
    outFields: "OBJECTID",
    floor: CURB_FLOOR,
    geometryPrecision: 7,
  })) {
    for (const feature of page) {
      for (const ring of polygonsOf(feature.geometry).flat()) {
        for (let at = 1; at < ring.length; at++) {
          index.add(
            projectX(ring[at - 1][0]),
            projectY(ring[at - 1][1]),
            projectX(ring[at][0]),
            projectY(ring[at][1]),
          );
        }
      }
    }
  }
  return index;
}

/** Fetch the region's walkable centerlines; a city street is as wide as its curbs stand apart at its middle. */
export async function fetchPhlStreets(): Promise<Segment[]> {
  const [rows, curbs] = await Promise.all([
    phlLayer<StreetRow>({
      cacheName: "phl-streets",
      service: `${PHL_SERVICES}/Street_Centerline/FeatureServer/0`,
      where: "1=1",
      outFields: "OBJECTID,seg_id,stname,class,responsibl",
      floor: STREET_FLOOR,
    }),
    fetchCurbs(),
  ]);
  const segments: Segment[] = [];
  const classes = new Map<number, number>();
  const tally = emptyTally();
  let kept = 0;
  let stricken = 0;
  for (const feature of rows) {
    const row = (feature.properties ?? {}) as StreetRow & {
      responsibl?: string;
    };
    const streetClass = row.class ?? 0;
    const name = (row.stname ?? "").trim();
    classes.set(streetClass, (classes.get(streetClass) ?? 0) + 1);
    const roadType = roadTypeOfClass(streetClass, name);
    if (roadType === null) {
      continue;
    } else if (row.responsibl === "STRICKEN") {
      stricken += 1;
      continue;
    }
    kept += 1;
    // The layer is the city's own, and its boundary streets run just past the land's edge.
    appendLines(segments, feature.geometry, () => true, tally, {
      physicalId: row.seg_id ?? 0,
      roadType,
      streetWidth: 0,
      postedSpeed: 0,
      flags: roadType === ROAD_BRIDGE ? FLAG_STRUCTURE : 0,
      name,
    });
  }
  const widths: number[] = [];
  for (const segment of segments) {
    if (segment.roadType !== ROAD_PATH) {
      const [middle] = stations(segment.points, Number.POSITIVE_INFINITY);
      segment.streetWidth = middle === undefined ? 0 : curbs.widthFeet(middle);
      widths.push(segment.streetWidth);
    }
  }
  const measured = widths
    .filter((width) => width > 0)
    .sort((left, right) => left - right);
  const quantile = (share: number): number =>
    measured[Math.floor(share * (measured.length - 1))];
  console.error(
    `  phl streets by class: ${[...classes]
      .sort(([left], [right]) => left - right)
      .map(([streetClass, count]) => `${streetClass}: ${count}`)
      .join(
        ", ",
      )}; ${stricken} stricken; ${describeTally("kept", kept, tally)}`,
  );
  console.error(
    `  phl widths: ${measured.length} of ${widths.length} streets between two curbs, quartiles` +
      ` ${quantile(0.25)}/${quantile(0.5)}/${quantile(0.75)} ft`,
  );
  return segments.concat(await fetchSuburbStreets());
}

const TREE_YEAR = 2026;
// Each year's inventory is a new layer under a new name.
const treeService = (year: number): string =>
  `${PHL_SERVICES}/ppr_tree_inventory_${year}/FeatureServer/0`;
const TREE_FLOOR = 150_000;

// What the inventory writes in the genus place for a row that names no tree.
const PHL_NOT_A_GENUS: ReadonlySet<string> = new Set([
  "",
  "SHRUB",
  "STUMP",
  "UNKNOWN",
  "VACANT",
]);
// The inventory's misspellings, and a common name where the genus belongs.
const PHL_GENUS_SPELLINGS: Readonly<Record<string, string>> = {
  CEDRELLA: "Toona",
  POPLAR: "Populus",
  SYRINGIA: "Syringa",
};
// Every genus the inventory named on 2026-12-29; another is a new species or a new misspelling.
const PHL_GENERA: ReadonlySet<string> = new Set(
  (
    "Abies Acer Aesculus Ailanthus Albizia Alnus Amelanchier Asimina Betula Broussonetia Carpinus Carya Castanea" +
    " Casuarina Catalpa Cedrus Celtis Cercidiphyllum Cercis Chamaecyparis Chionanthus Cladrastis Cornus Corylus" +
    " Cotinus Crataegus Cryptomeria Cuprocyparis Cupressus Diospyros Elaeagnus Eucommia Euonymus Fagus Ficus" +
    " Franklinia Fraxinus Ginkgo Gleditsia Gymnocladus Halesia Hamamelis Hibiscus Ilex Juglans Juniperus Kalopanax" +
    " Koelreuteria Laburnum Lagerstroemia Larix Liquidambar Liriodendron Maackia Maclura Magnolia Malus Metasequoia" +
    " Morus Nyssa Ostrya Oxydendrum Parrotia Paulownia Phellodendron Picea Pinus Platanus Populus Prunus Pseudotsuga" +
    " Pyrus Quercus Rhus Robinia Rosa Salix Sassafras Sorbus Stewartia Styphnolobium Styrax Syringa Taxodium Taxus" +
    " Tetradium Thuja Tilia Toona Tsuga Ulmus Viburnum Zelkova"
  ).split(" "),
);

/** The genus an inventory name ("GINKGO BILOBA - GINKGO") opens with, or null for a row naming no tree; throws on a new one. */
export function genusOfTreeName(
  name: string | null | undefined,
): string | null {
  const [latin = ""] = (name ?? "").trim().split(" - ");
  const [word = ""] = latin.trim().split(/\s+/);
  if (PHL_NOT_A_GENUS.has(word.toUpperCase())) {
    return null;
  }
  const genus =
    PHL_GENUS_SPELLINGS[word.toUpperCase()] ?? genusOfLatinName(latin);
  if (genus === null || !PHL_GENERA.has(genus)) {
    throw new Error(`scripts/phl.ts has no genus for the tree "${name}"`);
  }
  return genus;
}

// ArcGIS answers a missing service with a 200 and an error body.
async function newerTreeLayer(): Promise<boolean> {
  return await fetchArcgis<{ name?: string }>(
    `${treeService(TREE_YEAR + 1)}?f=json`,
  ).then(
    ({ name }) => name !== undefined,
    () => false,
  );
}

/** Fetch the city's street and park trees that name a genus. */
export async function fetchPhlTrees(): Promise<Tree[]> {
  if (await newerTreeLayer()) {
    throw new Error(
      `the city has published ppr_tree_inventory_${TREE_YEAR + 1}: raise TREE_YEAR in scripts/phl.ts`,
    );
  }
  const trees: Tree[] = [];
  const genera = new Map<string, number>();
  let rows = 0;
  let unplaced = 0;
  let unnamed = 0;
  for await (const page of phlPages<{
    tree_name?: string | null;
    tree_dbh?: number | null;
  }>({
    cacheName: `phl-trees-${TREE_YEAR}`,
    service: treeService(TREE_YEAR),
    where: "1=1",
    outFields: "OBJECTID,tree_name,tree_dbh",
    floor: TREE_FLOOR,
  })) {
    rows += page.length;
    for (const feature of page) {
      const genus = genusOfTreeName(feature.properties?.tree_name);
      const point = pointOf(feature.geometry);
      if (genus === null) {
        unnamed += 1;
      } else if (point === null) {
        unplaced += 1;
      } else {
        genera.set(genus, (genera.get(genus) ?? 0) + 1);
        trees.push({
          ...point,
          dbhInches: Math.max(0, feature.properties?.tree_dbh ?? 0),
          genus,
        });
      }
    }
  }
  const trunks = trees
    .map(({ dbhInches }) => dbhInches)
    .filter((inches) => inches > 0)
    .sort((left, right) => left - right);
  console.error(
    `  phl trees: ${trees.length} of ${rows} rows (${unnamed} without a genus, ${unplaced} unplaced),` +
      ` median ${trunks[Math.floor(trunks.length / 2)]} in over ${trunks.length} measured trunks, ${genera.size} genera: ${[
        ...genera,
      ]
        .sort(([, left], [, right]) => right - left)
        .map(([genus, count]) => `${genus} ${count}`)
        .join(", ")}`,
  );
  return trees;
}

// 'Loss' is canopy gone by 2018; the other two together are what stood that year.
const CANOPY_WHERE = "CLASS_NAME IN ('No Change','Gain')";
const CANOPY_FLOOR = 440_000;
// About 0.4 m, under half a cell of the mask the polygons are drawn into.
const CANOPY_OFFSET_DEGREES = 0.000004;

// Meta/WRI's 1 m global canopy height model; quadkey tiles of uint8 meters on web mercator.
const CHM_TILES: readonly string[] = [
  "032010102",
  "032010103",
  "032010120",
  "032010121",
];
const chmUrl = (tile: string): string =>
  `https://dataforgood-fb-data.s3.amazonaws.com/forests/v1/alsgedi_global_v6_float/chm/${tile}.tif`;
const TRACE_CACHE = "phl-canopy-trace";
const PROGRESS_ROWS = 20;

async function openChm(): Promise<GeoImage[]> {
  const images: GeoImage[] = [];
  for (const tile of CHM_TILES) {
    const path = await cachedFile(`meta-chm-${tile}`, chmUrl(tile), () =>
      fetchBytes(chmUrl(tile), { attempts: MAX_ATTEMPTS }),
    );
    const image = await openImage(path);
    checkGrid(
      `the Meta canopy height tile ${tile}`,
      image,
      WEB_MERCATOR_EPSG,
      image.getResolution()[0],
    );
    images.push(image);
  }
  return images;
}

async function fetchCanopyPages(): Promise<PackedPolygons[]> {
  const pages: PackedPolygons[] = [];
  for await (const page of phlPages<unknown>({
    cacheName: "phl-canopy",
    service: PHL_CANOPY_SOURCE_URL,
    where: CANOPY_WHERE,
    outFields: "OBJECTID",
    floor: CANOPY_FLOOR,
    geometryPrecision: 7,
    maxAllowableOffset: CANOPY_OFFSET_DEGREES,
  })) {
    const packer = new PolygonPacker();
    for (const feature of page) {
      for (const polygon of polygonsOf(feature.geometry)) {
        for (const ring of polygon) {
          packer.ring(ring);
        }
        packer.endPolygon();
      }
    }
    pages.push(packer.finish());
  }
  return pages;
}

interface CellRange {
  first: number;
  last: number;
}

/** A sparse mask of 1 m cells in square blocks, holding only the blocks asked for. */
export class BlockMask {
  /** One byte a cell, row by row, per block key. */
  readonly blocks = new Map<number, Uint8Array>();

  constructor(readonly wanted: ReadonlySet<number>) {}

  /** Set the cells whose centers the polygon covers by the even-odd rule; rings are [column, row, …] in cells. */
  fill(rings: readonly Float64Array[]): void {
    let top = Number.POSITIVE_INFINITY;
    let bottom = Number.NEGATIVE_INFINITY;
    for (const ring of rings) {
      for (let at = 1; at < ring.length; at += 2) {
        top = Math.min(top, ring[at]);
        bottom = Math.max(bottom, ring[at]);
      }
    }
    const firstRow = Math.ceil(top - 0.5);
    const rows = Math.ceil(bottom - 0.5) - firstRow;
    const crossings: number[][] = Array.from({ length: rows }, () => []);
    for (const ring of rings) {
      for (
        let at = 0, previous = ring.length - 2;
        at < ring.length;
        previous = at, at += 2
      ) {
        const fromY = ring[previous + 1];
        const toY = ring[at + 1];
        const slope = (ring[at] - ring[previous]) / (toY - fromY);
        const last = Math.ceil(Math.max(fromY, toY) - 0.5);
        for (
          let row = Math.ceil(Math.min(fromY, toY) - 0.5);
          row < last;
          row++
        ) {
          crossings[row - firstRow].push(
            ring[previous] + (row + 0.5 - fromY) * slope,
          );
        }
      }
    }
    crossings.forEach((columns, offset) => {
      columns.sort((left, right) => left - right);
      for (let at = 0; at + 1 < columns.length; at += 2) {
        this.span(firstRow + offset, {
          first: Math.ceil(columns[at] - 0.5),
          last: Math.ceil(columns[at + 1] - 0.5) - 1,
        });
      }
    });
  }

  private span(row: number, { first, last }: CellRange): void {
    const blockRow = Math.floor(row / BLOCK);
    for (
      let blockColumn = Math.floor(first / BLOCK);
      blockColumn * BLOCK <= last;
      blockColumn++
    ) {
      const key = blockRow * BLOCK_KEY_STRIDE + blockColumn;
      if (!this.wanted.has(key)) {
        continue;
      }
      let block = this.blocks.get(key);
      if (block === undefined) {
        block = new Uint8Array(BLOCK * BLOCK);
        this.blocks.set(key, block);
      }
      const start = (row - blockRow * BLOCK) * BLOCK;
      const left = blockColumn * BLOCK;
      block.fill(
        1,
        start + Math.max(0, first - left),
        start + Math.min(BLOCK, last - left + 1),
      );
    }
  }
}

/** The cells of a square mask within a radius of a set cell, itself included. */
export function withinReach(
  mask: Uint8Array,
  size: number,
  radius: number,
): Uint8Array {
  // How far along its own row each cell's nearest set cell is.
  const along = new Float64Array(mask.length).fill(Number.POSITIVE_INFINITY);
  for (let row = 0; row < size; row++) {
    const start = row * size;
    for (let column = 0, last = -Infinity; column < size; column++) {
      last = mask[start + column] === 1 ? column : last;
      along[start + column] = column - last;
    }
    for (let column = size - 1, last = Infinity; column >= 0; column--) {
      last = mask[start + column] === 1 ? column : last;
      along[start + column] = Math.min(along[start + column], last - column);
    }
  }
  const reached = new Uint8Array(mask.length);
  for (let step = -Math.floor(radius); step <= radius; step++) {
    const reach = Math.sqrt(radius * radius - step * step);
    const lastRow = Math.min(size, size - step);
    for (let row = Math.max(0, -step); row < lastRow; row++) {
      const from = (row + step) * size;
      const into = row * size;
      for (let column = 0; column < size; column++) {
        if (along[from + column] <= reach) {
          reached[into + column] = 1;
        }
      }
    }
  }
  return reached;
}

/** The set cells of a square mask in patches a disk of the radius fits in, with their ragged edges. */
export function widePatches(
  mask: Uint8Array,
  size: number,
  radius: number,
): Uint8Array {
  const outside = mask.map((cell) => 1 - cell);
  const core = withinReach(outside, size, radius).map((cell) => 1 - cell);
  return withinReach(core, size, radius + FRINGE_METERS).map(
    (cell, at) => cell & mask[at],
  );
}

// One height tile's cells over a row of blocks.
interface HeightWindow {
  image: GeoImage;
  left: number;
  top: number;
  width: number;
  height: number;
  meters: Uint8Array;
}

async function readWindow(
  image: GeoImage,
  mappings: readonly BlockMapping[],
): Promise<HeightWindow | null> {
  const left = Math.max(0, Math.min(...mappings.map((at) => at.minColumn)));
  const top = Math.max(0, Math.min(...mappings.map((at) => at.minRow)));
  const right = Math.min(
    image.getWidth(),
    Math.max(...mappings.map((at) => at.maxColumn)) + 1,
  );
  const bottom = Math.min(
    image.getHeight(),
    Math.max(...mappings.map((at) => at.maxRow)) + 1,
  );
  if (right <= left || bottom <= top) {
    return null;
  }
  const [meters] = (await image.readRasters({
    window: [left, top, right, bottom],
  })) as Uint8Array[];
  return {
    image,
    left,
    top,
    width: right - left,
    height: bottom - top,
    meters,
  };
}

// The height map over blocks of one row, by block column; a cell no tile covers is NaN.
async function readBlockHeights(
  images: readonly GeoImage[],
  originX: number,
  originY: number,
  blockRow: number,
  blockColumns: readonly number[],
): Promise<Map<number, Float32Array>> {
  const windows: { window: HeightWindow; mappings: BlockMapping[] }[] = [];
  for (const image of images) {
    const mappings = blockColumns.map((blockColumn) =>
      blockMapping(
        originX + blockColumn * BLOCK,
        originY - blockRow * BLOCK,
        image.getOrigin(),
        image.getResolution()[0],
        UTM_18N,
      ),
    );
    const window = await readWindow(image, mappings);
    if (window !== null) {
      windows.push({ window, mappings });
    }
  }
  return new Map(
    blockColumns.map((blockColumn, at) => {
      const heights = new Float32Array(BLOCK * BLOCK).fill(Number.NaN);
      for (const { window, mappings } of windows) {
        const mapping = mappings[at];
        for (let cell = 0; cell < heights.length; cell++) {
          const row = Math.floor(cell / BLOCK);
          const column = cell - row * BLOCK;
          const sourceColumn =
            Math.floor(mapping.columnAt(column, row)) - window.left;
          const sourceRow = Math.floor(mapping.rowAt(column, row)) - window.top;
          if (
            sourceColumn >= 0 &&
            sourceColumn < window.width &&
            sourceRow >= 0 &&
            sourceRow < window.height
          ) {
            heights[cell] =
              window.meters[sourceRow * window.width + sourceColumn];
          }
        }
      }
      return [blockColumn, heights];
    }),
  );
}

// A patch of trees the newer height map shows bare, wider than any one crown it might have missed.
const CLEARED_RADIUS_METERS = 12;
const FRINGE_METERS = 3;
// How far a block's cells can depend on its neighbors'.
const CLEARED_PAD = 2 * CLEARED_RADIUS_METERS + FRINGE_METERS + 1;
// The tiler's own floor for a crown.
const BARE_METERS = 0.5;

/**
 * Take the trees cleared since the source was drawn out of the mask; answers how many cells went.
 * Left in, they stand at their neighbors' height up to a block's edge and at none past it.
 */
async function dropClearedTrees(
  mask: BlockMask,
  images: readonly GeoImage[],
  originX: number,
  originY: number,
): Promise<number> {
  const rows = Map.groupBy(mask.blocks.keys(), (key) =>
    Math.floor(key / BLOCK_KEY_STRIDE),
  );
  const bare = new Map<number, Uint8Array>();
  for (const [blockRow, keys] of rows) {
    const heights = await readBlockHeights(
      images,
      originX,
      originY,
      blockRow,
      keys.map((key) => key - blockRow * BLOCK_KEY_STRIDE),
    );
    for (const [blockColumn, meters] of heights) {
      const key = blockRow * BLOCK_KEY_STRIDE + blockColumn;
      const trees = mask.blocks.get(key) as Uint8Array;
      bare.set(
        key,
        trees.map((tree, cell) => (meters[cell] <= BARE_METERS ? tree : 0)),
      );
    }
  }
  const size = BLOCK + 2 * CLEARED_PAD;
  let dropped = 0;
  for (const [key, trees] of mask.blocks) {
    if (bare.get(key)?.includes(1) !== true) {
      continue;
    }
    const around = new Uint8Array(size * size);
    for (let row = 0; row < size; row++) {
      for (let column = 0; column < size; column++) {
        const down = Math.floor((row - CLEARED_PAD) / BLOCK);
        const right = Math.floor((column - CLEARED_PAD) / BLOCK);
        const cell =
          (row - CLEARED_PAD - down * BLOCK) * BLOCK +
          (column - CLEARED_PAD - right * BLOCK);
        around[row * size + column] =
          bare.get(key + down * BLOCK_KEY_STRIDE + right)?.[cell] ?? 0;
      }
    }
    const cleared = widePatches(around, size, CLEARED_RADIUS_METERS);
    for (let cell = 0; cell < trees.length; cell++) {
      const row = Math.floor(cell / BLOCK);
      const column = cell - row * BLOCK;
      if (cleared[(row + CLEARED_PAD) * size + column + CLEARED_PAD] === 1) {
        trees[cell] = 0;
        dropped += 1;
      }
    }
  }
  return dropped;
}

// One part of the region's canopy: how its source is drawn into 1 m blocks, and what its trace is keyed on.
interface CanopyPart {
  name: string;
  land: (outlines: PhlLand) => Polygon[];
  heightDir: string;
  source: Record<string, unknown>;
  /** Whether the source is older than the heights, so may show trees that have since been cleared. */
  outdated: boolean;
  /** Draw the source into the mask's blocks; answers what was drawn, for the log. */
  draw: (mask: BlockMask, originX: number, originY: number) => Promise<string>;
}

// The survey's polygons part a crown that grew into its old core and its new ring, and join a
// forest into one, so they are drawn into 1 m blocks and traced back out, as St. Louis's cover is.
async function drawSurvey(
  mask: BlockMask,
  originX: number,
  originY: number,
): Promise<string> {
  const pages = await fetchCanopyPages();
  let fetched = 0;
  for (const page of pages) {
    fetched += polygonCount(page);
    for (let polygon = 0; polygon < polygonCount(page); polygon++) {
      const rings: Float64Array[] = [];
      for (
        let ring = page.polygonStarts[polygon];
        ring < page.polygonStarts[polygon + 1];
        ring++
      ) {
        const start = page.ringStarts[ring];
        const cells = new Float64Array((page.ringStarts[ring + 1] - start) * 2);
        for (let at = 0; at < cells.length; at += 2) {
          const vertex = start + at / 2;
          const { x: easting, y: northing } = forwardTmerc(
            UTM_18N,
            page.lng[vertex],
            page.lat[vertex],
          );
          cells[at] = easting - originX;
          cells[at + 1] = originY - northing;
        }
        rings.push(cells);
      }
      mask.fill(rings);
    }
  }
  return `${fetched} survey polygons`;
}

async function traceCanopy(
  { name, heightDir, outdated, draw }: CanopyPart,
  land: Polygon[],
): Promise<StlCanopy> {
  const started = performance.now();
  const seconds = (): string =>
    ((performance.now() - started) / 1000).toFixed(1).padStart(6);
  const box = boxOf(land);
  const corners = [
    forwardTmerc(UTM_18N, box.west, box.south),
    forwardTmerc(UTM_18N, box.east, box.south),
    forwardTmerc(UTM_18N, box.west, box.north),
    forwardTmerc(UTM_18N, box.east, box.north),
  ];
  const eastings = corners.map(({ x: easting }) => easting);
  const northings = corners.map(({ y: northing }) => northing);
  const originX = Math.floor(Math.min(...eastings) / BLOCK) * BLOCK;
  const originY = Math.ceil(Math.max(...northings) / BLOCK) * BLOCK;
  const rows: CellRange = {
    first: 0,
    last: Math.floor((originY - Math.min(...northings)) / BLOCK),
  };
  const columns: CellRange = {
    first: 0,
    last: Math.floor((Math.max(...eastings) - originX) / BLOCK),
  };
  const wanted = landBlocks(land, originX, originY, rows, columns, UTM_18N);
  const mask = new BlockMask(wanted);
  const drawn = await draw(mask, originX, originY);
  console.error(
    `  [${seconds()}s] ${name} canopy: ${drawn} drawn into ${mask.blocks.size} blocks of ${BLOCK} m`,
  );

  const images = await openChm();
  if (outdated) {
    const cleared = await dropClearedTrees(mask, images, originX, originY);
    console.error(
      `  [${seconds()}s] ${name} canopy: ${(cleared / 1e6).toFixed(2)} km² of trees cleared since dropped`,
    );
  }
  const cut = landCutter(land);
  await mkdir(heightDir, { recursive: true });
  const grid: Grid = {
    originX,
    originY,
    width: BLOCK,
    height: BLOCK,
    cellMeters: 1,
    projection: UTM_18N,
  };
  const result: StlCanopy = {
    polygons: [],
    fetched: 0,
    dropped: 0,
    heightTiles: [],
  };
  let cells = 0;
  for (let blockRow = rows.first; blockRow <= rows.last; blockRow++) {
    const kept: number[] = [];
    for (
      let blockColumn = columns.first;
      blockColumn <= columns.last;
      blockColumn++
    ) {
      const block = mask.blocks.get(blockRow * BLOCK_KEY_STRIDE + blockColumn);
      if (block === undefined) {
        continue;
      }
      const drawn = polygonsOfMask(
        block,
        BLOCK,
        BLOCK,
        SIMPLIFY_METERS,
        MINIMUM_SQUARE_METERS,
      );
      result.fetched += drawn.polygons.length + drawn.dropped;
      cells += drawn.cells;
      result.dropped += drawn.dropped;
      const before = result.polygons.length;
      for (const rings of drawn.polygons) {
        const { pieces } = await cut(
          rings.map((ring) =>
            ringToCoords(ring, grid, blockColumn * BLOCK, blockRow * BLOCK),
          ),
        );
        result.polygons.push(...pieces);
      }
      if (result.polygons.length > before) {
        kept.push(blockColumn);
      }
    }
    if (kept.length > 0) {
      for (const [blockColumn, heights] of await readBlockHeights(
        images,
        originX,
        originY,
        blockRow,
        kept,
      )) {
        const path = join(heightDir, `${blockRow}-${blockColumn}.tif`);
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
    if ((blockRow + 1) % PROGRESS_ROWS === 0 || blockRow === rows.last) {
      console.error(
        `  [${seconds()}s] ${name} canopy: ${blockRow + 1}/${rows.last + 1} block rows, ${result.polygons.length} polygons`,
      );
    }
  }
  console.error(
    `  ${name} canopy: ${result.fetched} traced polygons, ${result.polygons.length} on land, ${(cells / 1e6).toFixed(2)} km² drawn` +
      ` (${result.dropped} specks under ${MINIMUM_SQUARE_METERS} m² dropped), ${result.heightTiles.length} height tiles`,
  );
  return result;
}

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
  return polygons === null || polygons.length !== count
    ? null
    : { polygons, fetched, dropped, heightTiles };
}

const CANOPY_PARTS: readonly CanopyPart[] = [
  {
    name: "phl",
    land: ({ city }) => city,
    heightDir: join(CACHE_DIR, "phl-chm"),
    source: {
      canopy: PHL_CANOPY_SOURCE_URL,
      where: CANOPY_WHERE,
      offset: CANOPY_OFFSET_DEGREES,
    },
    outdated: false,
    draw: drawSurvey,
  },
  {
    name: "phl suburbs",
    land: ({ added }) => added,
    heightDir: join(CACHE_DIR, "phl-suburb-chm"),
    source: {
      canopy: SUBURB_CANOPY_URL,
      classes: CANOPY_CLASSES,
      clearedRadiusMeters: CLEARED_RADIUS_METERS,
      fringeMeters: FRINGE_METERS,
    },
    outdated: true,
    draw: async (mask, originX, originY) =>
      `${await drawSuburbCanopy(mask, originX, originY)} blocks of the EPA's land cover`,
  },
];

// Cached on the sources, the land and the trace's constants.
async function tracedPart(part: CanopyPart): Promise<StlCanopy> {
  const land = part.land(await fetchPhlOutlines());
  const key = JSON.stringify({
    ...part.source,
    chm: CHM_TILES.map(chmUrl),
    land: createHash("sha256").update(JSON.stringify(land)).digest("hex"),
    block: BLOCK,
    simplifyMeters: SIMPLIFY_METERS,
    minimumSquareMeters: MINIMUM_SQUARE_METERS,
  });
  const held = await heldTrace(key);
  if (held !== null) {
    console.error(
      `  ${TRACE_CACHE}: ${held.polygons.length} polygons from .cache`,
    );
    return held;
  }
  const traced = await traceCanopy(part, land);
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

async function buildPhlCanopy(): Promise<StlCanopy> {
  const whole: StlCanopy = {
    polygons: [],
    fetched: 0,
    dropped: 0,
    heightTiles: [],
  };
  for (const part of CANOPY_PARTS) {
    const traced = await tracedPart(part);
    whole.polygons = whole.polygons.concat(traced.polygons);
    whole.fetched += traced.fetched;
    whole.dropped += traced.dropped;
    whole.heightTiles.push(...traced.heightTiles);
  }
  return whole;
}

// Memoized: the canopy and the height stages both ask.
let phlCanopyRun: Promise<StlCanopy> | null = null;

/** The region's canopy and the height tiles cut to it, traced once per run. */
export function phlCanopy(): Promise<StlCanopy> {
  phlCanopyRun ??= buildPhlCanopy();
  return phlCanopyRun;
}

const PEDESTRIAN_NETWORK_SERVICE =
  "https://arcgis.dvrpc.org/portal/rest/services/Transportation/pedestriannetwork_lines/FeatureServer/0";
// `state` reads PA on New Jersey rows too, so the county is what picks a part; type 2 is crosswalks.
const SIDEWALK_COUNTIES: readonly {
  county: string;
  floor: number;
  area: "upperDarby" | "camden" | null; // null reads the whole county
}[] = [
  { county: "PHILADELPHIA", floor: 84_000, area: null },
  { county: "DELAWARE", floor: 12_000, area: "upperDarby" },
  { county: "CAMDEN", floor: 6_000, area: "camden" },
];

async function fetchSidewalkEdges(): Promise<EdgeIndex> {
  const outlines = await fetchPhlOutlines();
  const index = new EdgeIndex();
  for (const { county, floor, area } of SIDEWALK_COUNTIES) {
    let lines = 0;
    for await (const page of phlPages<unknown>({
      cacheName: `dvrpc-${county === "PHILADELPHIA" ? "phl" : county.toLowerCase()}-sidewalks`,
      service: PEDESTRIAN_NETWORK_SERVICE,
      where: `county='${county}' AND line_type=1`,
      outFields: "OBJECTID",
      floor,
      geometryPrecision: 7,
      ...(area === null ? {} : { box: boxOf(outlines[area]) }),
    })) {
      for (const feature of page) {
        for (const line of lineStringsOf(feature.geometry)) {
          lines += 1;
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
    }
    console.error(
      `  phl survey: ${lines} DVRPC sidewalk lines in ${county.toLowerCase()}, ${index.pieces} pieces in all`,
    );
  }
  return index;
}

/** The per-side sidewalk survey: DVRPC maps every sidewalk in its counties, so no line near a side means bare. */
export const PHL_SURVEY = async (): Promise<Survey> =>
  edgeSurvey(await fetchSidewalkEdges(), EDGE_TOLERANCE_METERS);

interface BuildingRow {
  base_elevation?: number | null;
  approx_hgt?: number | null;
  max_hgt?: number | null;
}

const BUILDING_FLOOR = 540_000;

/** Roof height in feet: the roof's own, or the highest point on it where only that is recorded. */
export function roofFeet({ approx_hgt, max_hgt }: BuildingRow): number {
  const roof = approx_hgt ?? 0;
  return roof > 0 ? roof : Math.max(0, max_hgt ?? 0);
}

/** Fetch the region's building footprints with their roof heights. */
export async function fetchPhlBuildings(
  land: LandContext,
): Promise<HeightedBuilding[]> {
  const buildings: HeightedBuilding[] = [];
  let rows = 0;
  let flat = 0;
  for await (const page of phlPages<BuildingRow>({
    cacheName: "phl-buildings",
    service: `${PHL_SERVICES}/LI_BUILDING_FOOTPRINTS/FeatureServer/0`,
    where: "1=1",
    outFields: "OBJECTID,base_elevation,approx_hgt,max_hgt",
    floor: BUILDING_FLOOR,
    geometryPrecision: 7,
  })) {
    rows += page.length;
    for (const feature of page) {
      const row = feature.properties ?? {};
      const feet = roofFeet(row);
      if (feet <= 0) {
        flat += 1;
        continue;
      }
      for (const polygon of toPolygons(polygonsOf(feature.geometry))) {
        // Any vertex on land, so a pier building past the river's edge is kept.
        if (polygon[0].some(land.onLand)) {
          buildings.push({
            polygon,
            heightMeters: feet * FEET_TO_METERS,
            baseElevationMeters: (row.base_elevation ?? 0) * FEET_TO_METERS,
          });
        }
      }
    }
  }
  console.error(
    `  phl buildings: ${buildings.length} polygons of ${rows} rows (${flat} without a height)`,
  );
  // One roof in Camden's port reads 433 m, in the flight and in Overture alike.
  const camden = (
    await fetchAreaBuildings("camden", await readHeights("camden"))
  ).filter(({ heightMeters }) => heightMeters <= CAMDEN_TALLEST_METERS);
  return [...buildings, ...(await fetchUpperDarbyBuildings()), ...camden];
}

/** One land-use parcel: the city's two-digit code and its polygons. */
export interface LandUseParcel {
  code: number;
  parts: Polygon[];
}

/** Read the parcels of the city's 2023 land-use map under some of its two-digit codes. */
export async function* landUsePolygons(
  codes: readonly number[],
  floor: number,
): AsyncGenerator<LandUseParcel> {
  for await (const page of phlPages<{ c_dig2?: number }>({
    cacheName: `phl-land-use-${codes.join("-")}`,
    service: `${PHL_SERVICES}/Land_Use/FeatureServer/0`,
    where: `c_dig2 IN (${codes.join(",")})`,
    outFields: "OBJECTID,c_dig2",
    floor,
    geometryPrecision: 6,
  })) {
    for (const feature of page) {
      yield {
        code: feature.properties?.c_dig2 ?? 0,
        parts: toPolygons(polygonsOf(feature.geometry)),
      };
    }
  }
}

if (import.meta.main) {
  const streets = await fetchPhlStreets();
  reportSurvey(streets, await fetchSidewalkEdges(), (segment: SidedSegment) =>
    segment.streetWidth === 0 ? "assumed width" : "own width",
  );
}
