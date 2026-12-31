// Camden and Upper Darby (with Millbourne and East Lansdowne), beside Philadelphia: the two states' road
// layers, DVRPC's building outlines and land use, and the EPA's land cover. None names its trees.

import { cachedFile } from "./cache";
import { boxOf, type HeightedBuilding } from "./geometry";
import { unzip } from "./gtfs";
import { fetchBytes } from "./http";
import type { Polygon } from "./overpass";
import { vertexMean } from "./overture-buildings";
import { fetchPhlOutlines, insideAdded, phlLayer, phlPages } from "./phl-land";
import {
  appendLines,
  BLOCK,
  BLOCK_KEY_STRIDE,
  CANOPY_CLASSES,
  checkGrid,
  describeTally,
  emptyTally,
  type GeoJsonGeometry,
  lineStringsOf,
  openImage,
  polygonsOf,
  toPolygons,
} from "./stl";
import { ROAD_PATH, ROAD_STREET, type RoadType, type Segment } from "./streets";

const MAX_ATTEMPTS = 5;
const FEET_TO_METERS = 0.3048;

// The states number their roads apart, and apart from the city's own ids.
const CAMDEN_ID_OFFSET = 100_000_000;
const LOCAL_ID_OFFSET = 200_000_000;
const STATE_ID_OFFSET = 300_000_000;

const NJ_ROADS_SERVICE =
  "https://services2.arcgis.com/XVOqAjTOJ5P6ngMu/arcgis/rest/services/Tran_road/FeatureServer/0";
const PENNDOT_SERVICES =
  "https://gis.penndot.gov/arcgis/rest/services/opendata";
// 5,914 around Camden, 1,812 in the three municipalities and 218 around them on 2026-12-29.
const NJ_ROAD_FLOOR = 5_600;
const LOCAL_ROAD_FLOOR = 1_700;
const STATE_ROAD_FLOOR = 200;

// New Jersey's road classes, named by the layer. Null is left out.
const NJ_ROAD_TYPES: Readonly<Record<string, RoadType | null>> = {
  S1100: null, // interstates, and the two toll bridges, whose walkway OpenStreetMap draws
  S1200: ROAD_STREET,
  S1400: ROAD_STREET,
  S1500: ROAD_PATH, // vehicular trail
  S1630: null, // ramp
  S1640: null, // service drive
  S1710: ROAD_PATH, // walkway: courts closed to traffic
  S1720: ROAD_PATH, // stairway
  S1730: null, // alley, unnamed
  S1740: null, // private service road
  S1780: null, // parking lot
  S1820: ROAD_PATH, // trail
  S1830: null, // bridle path
  "99999": null, // private drives without a name
};

interface NjRoadRow {
  ROADCLASS?: string;
  LST_PNAME?: string | null;
}

interface LocalRoadRow {
  LRS_ID?: number;
  LR_NAME?: string | null;
  LR_TYPE?: string | null;
  CART_WAY_WIDTH?: number | null;
  ROAD_TYPE?: string | null;
}

interface StateRoadRow {
  OBJECTID?: number;
  ST_RT_NO?: string;
  SEG_NO?: string;
  STREET_NAME?: string | null;
  TOTAL_WIDTH?: number | null;
  ACCESS_CTRL?: string | null;
}

// PennDOT's own abbreviations, as the city's centerlines write the same words.
const PENNDOT_WORDS: Readonly<Record<string, string>> = {
  AV: "AVE",
  BL: "BLVD",
  CR: "CIR",
  LA: "LN",
  PK: "PIKE",
  SIXTYNINTH: "69TH",
  STREET: "ST",
};

/** A PennDOT road name in the city's spelling: "SIXTYNINTH ST BL" is "69TH ST BLVD". */
export function penndotName(...parts: (string | null | undefined)[]): string {
  return parts
    .flatMap((part) => (part ?? "").trim().split(/\s+/))
    .filter((word) => word !== "")
    .map((word) => PENNDOT_WORDS[word] ?? word)
    .join(" ");
}

type Line = [number, number][];

/** The point of a line nearest another, both [lng, lat]. */
export function nearestOn(
  line: Line,
  [lng, lat]: [number, number],
): [number, number] {
  const eastward = Math.cos((lat * Math.PI) / 180);
  let nearest: [number, number] = line[0];
  let shortest = Number.POSITIVE_INFINITY;
  for (let at = 1; at < line.length; at++) {
    const [fromLng, fromLat] = line[at - 1];
    const stepLng = line[at][0] - fromLng;
    const stepLat = line[at][1] - fromLat;
    const squared = (stepLng * eastward) ** 2 + stepLat ** 2;
    const along =
      squared === 0
        ? 0
        : Math.min(
            1,
            Math.max(
              0,
              ((lng - fromLng) * stepLng * eastward ** 2 +
                (lat - fromLat) * stepLat) /
                squared,
            ),
          );
    const point: [number, number] = [
      fromLng + along * stepLng,
      fromLat + along * stepLat,
    ];
    const distance = ((point[0] - lng) * eastward) ** 2 + (point[1] - lat) ** 2;
    if (distance < shortest) {
      shortest = distance;
      nearest = point;
    }
  }
  return nearest;
}

/** The line midway between a divided road's two roadways, and the meters between them. */
export function medianLine(
  line: Line,
  opposite: Line,
): { line: Line; meters: number } {
  let total = 0;
  const middle = line.map((point): [number, number] => {
    const across = nearestOn(opposite, point);
    total += Math.hypot(
      (across[0] - point[0]) * Math.cos((point[1] * Math.PI) / 180),
      across[1] - point[1],
    );
    return [(point[0] + across[0]) / 2, (point[1] + across[1]) / 2];
  });
  return { line: middle, meters: (total / line.length) * 111_320 };
}

async function fetchCamdenStreets(segments: Segment[]): Promise<void> {
  const { camden } = await fetchPhlOutlines();
  const rows = await phlLayer<NjRoadRow>({
    cacheName: "nj-roads-camden",
    service: NJ_ROADS_SERVICE,
    where: "1=1",
    outFields: "OBJECTID,ROADCLASS,LST_PNAME",
    floor: NJ_ROAD_FLOOR,
    geometryPrecision: 7,
    box: boxOf(camden),
  });
  const keep = await insideAdded("camden");
  const tally = emptyTally();
  let kept = 0;
  for (const { geometry, properties, id } of rows) {
    const roadClass = properties?.ROADCLASS ?? "";
    const roadType = NJ_ROAD_TYPES[roadClass];
    if (roadType === undefined) {
      throw new Error(
        `New Jersey's roads carry a class ${roadClass}, which scripts/phl-suburbs.ts has no reading of`,
      );
    } else if (roadType !== null) {
      kept += 1;
      const name = (properties?.LST_PNAME ?? "").trim();
      appendLines(segments, geometry, keep, tally, {
        physicalId: CAMDEN_ID_OFFSET + Number(id),
        roadType,
        streetWidth: 0,
        postedSpeed: 0,
        flags: 0,
        name: name === "UNNAMED SEGMENT" ? "" : name,
      });
    }
  }
  console.error(`  phl streets: ${describeTally("Camden", kept, tally)}`);
}

async function fetchUpperDarbyStreets(segments: Segment[]): Promise<void> {
  const { upperDarby } = await fetchPhlOutlines();
  const [local, state] = await Promise.all([
    phlLayer<LocalRoadRow>({
      cacheName: "penndot-local-upper-darby",
      service: `${PENNDOT_SERVICES}/pennsylvanialocalroads/MapServer/0`,
      where:
        "CTY_CODE='23' AND MUNICIPAL_NAME IN ('UPPER DARBY','EAST LANSDOWNE','MILLBOURNE')",
      outFields: "OBJECTID,LRS_ID,LR_NAME,LR_TYPE,CART_WAY_WIDTH,ROAD_TYPE",
      floor: LOCAL_ROAD_FLOOR,
      pageSize: 1_000,
      geometryPrecision: 7,
    }),
    phlLayer<StateRoadRow>({
      cacheName: "penndot-state-upper-darby",
      service: `${PENNDOT_SERVICES}/roadwaysegments/MapServer/0`,
      where: "CTY_CODE='23'",
      outFields: "OBJECTID,ST_RT_NO,SEG_NO,STREET_NAME,TOTAL_WIDTH,ACCESS_CTRL",
      floor: STATE_ROAD_FLOOR,
      pageSize: 1_000,
      geometryPrecision: 7,
      box: boxOf(upperDarby),
    }),
  ]);
  const keep = await insideAdded("upperDarby");

  const localTally = emptyTally();
  const seen = new Set<number>();
  let turnedBack = 0;
  for (const { geometry, properties: row } of local) {
    // The P and N rows repeat a state road, or are not built.
    if (row?.ROAD_TYPE !== "R") {
      turnedBack += 1;
      continue;
    }
    const id = row.LRS_ID ?? 0;
    if (id === 0 || seen.has(id)) {
      throw new Error(`PennDOT's local road id ${id} is missing or repeated`);
    }
    seen.add(id);
    appendLines(segments, geometry, keep, localTally, {
      physicalId: LOCAL_ID_OFFSET + id,
      roadType: ROAD_STREET,
      streetWidth: Math.round(row.CART_WAY_WIDTH ?? 0),
      postedSpeed: 0,
      flags: 0,
      name: penndotName(row.LR_NAME, row.LR_TYPE),
    });
  }

  // A divided road is two rows, an even segment and the odd one after it, each on its own roadway.
  const stateTally = emptyTally();
  const keyOf = (route: string | undefined, segment: number): string =>
    `${route}/${segment}`;
  const byKey = new Map(
    state.map((feature) => [
      keyOf(feature.properties?.ST_RT_NO, Number(feature.properties?.SEG_NO)),
      feature,
    ]),
  );
  let divided = 0;
  for (const { geometry, properties: row } of state) {
    const segment = Number(row?.SEG_NO);
    const isOdd = segment % 2 === 1;
    if (
      row?.ACCESS_CTRL === "1" ||
      (isOdd && byKey.has(keyOf(row?.ST_RT_NO, segment - 1)))
    ) {
      continue;
    }
    const opposite = isOdd
      ? undefined
      : byKey.get(keyOf(row?.ST_RT_NO, segment + 1));
    let drawn: GeoJsonGeometry | null | undefined = geometry;
    let feet = row?.TOTAL_WIDTH ?? 0;
    const [line] = lineStringsOf(geometry);
    const [across] = lineStringsOf(opposite?.geometry);
    if (line !== undefined && across !== undefined) {
      const median = medianLine(line, across);
      drawn = { type: "LineString", coordinates: median.line };
      feet =
        (feet + (opposite?.properties?.TOTAL_WIDTH ?? feet)) / 2 +
        median.meters / FEET_TO_METERS;
      divided += 1;
    }
    appendLines(segments, drawn, keep, stateTally, {
      physicalId: STATE_ID_OFFSET + (row?.OBJECTID ?? 0),
      roadType: ROAD_STREET,
      streetWidth: Math.round(feet),
      postedSpeed: 0,
      flags: 0,
      name: penndotName(row?.STREET_NAME),
    });
  }
  console.error(
    `  phl streets: ${describeTally("Upper Darby local", seen.size, localTally)}, ${turnedBack} turned back to it left out;` +
      ` ${describeTally("state", state.length, stateTally)}, ${divided} divided roads drawn once`,
  );
}

/** Fetch the two added areas' walkable streets. */
export async function fetchSuburbStreets(): Promise<Segment[]> {
  const segments: Segment[] = [];
  await fetchCamdenStreets(segments);
  await fetchUpperDarbyStreets(segments);
  return segments;
}

const DVRPC_SERVICES = "https://arcgis.dvrpc.org/portal/rest/services";
const BUILDING_FLOOR = 40_000; // 40,833 in the box on 2026-12-29

/** Fetch Upper Darby's building outlines, whose heights DVRPC estimated in feet from 2015 lidar. */
export async function fetchUpperDarbyBuildings(): Promise<HeightedBuilding[]> {
  const { upperDarby } = await fetchPhlOutlines();
  const keep = await insideAdded("upperDarby");
  const buildings: HeightedBuilding[] = [];
  let rows = 0;
  let flat = 0;
  for await (const page of phlPages<{ height_estimate?: number | null }>({
    cacheName: "dvrpc-buildings-upper-darby",
    service: `${DVRPC_SERVICES}/structures/impervious_2015_delaware/FeatureServer/0`,
    where: "class='Building'",
    outFields: "OBJECTID,height_estimate",
    floor: BUILDING_FLOOR,
    geometryPrecision: 7,
    box: boxOf(upperDarby),
  })) {
    rows += page.length;
    for (const { geometry, properties } of page) {
      const feet = properties?.height_estimate ?? 0;
      for (const polygon of toPolygons(polygonsOf(geometry))) {
        if (!keep(vertexMean(polygon))) {
          continue;
        }
        if (feet > 0) {
          buildings.push({
            polygon,
            heightMeters: feet * FEET_TO_METERS,
            baseElevationMeters: 0,
          });
        } else {
          flat += 1;
        }
      }
    }
  }
  console.error(
    `  phl buildings: ${buildings.length} in Upper Darby of ${rows} around it (${flat} without a height)`,
  );
  return buildings;
}

const LAND_USE_FLOOR = 150; // 160 on 2026-12-29

/** Fetch the two added areas' industrial land. */
export async function fetchSuburbIndustry(): Promise<Polygon[][]> {
  const rows = await phlLayer<unknown>({
    cacheName: "dvrpc-industrial",
    service: `${DVRPC_SERVICES}/planning/dvrpc_landuse_2023/FeatureServer/0`,
    where:
      "lu23catn='Industrial' AND mun_name IN ('Upper Darby Township','Millbourne Borough','East Lansdowne Borough','Camden City')",
    outFields: "OBJECTID",
    floor: LAND_USE_FLOOR,
    geometryPrecision: 6,
  });
  return rows.map(({ geometry }) => toPolygons(polygonsOf(geometry)));
}

/** The EPA's one-meter land cover for Philadelphia's metropolitan area, from 2012 imagery. */
export const SUBURB_CANOPY_URL =
  "https://enviroatlas.epa.gov/download/PhiPA_MULC_tif.zip";
const LAND_COVER_ENTRY = "/PhiPA_MULC.tif";
const UTM_18N_EPSG = 26918;

async function landCoverPath(): Promise<string> {
  return await cachedFile(
    "enviroatlas-phipa-mulc",
    SUBURB_CANOPY_URL,
    async () => {
      const zip = await fetchBytes(SUBURB_CANOPY_URL, {
        attempts: MAX_ATTEMPTS,
      });
      const [raster] = unzip(zip, (name) =>
        name.endsWith(LAND_COVER_ENTRY),
      ).values();
      if (raster === undefined) {
        throw new Error(`${SUBURB_CANOPY_URL} holds no ${LAND_COVER_ENTRY}`);
      }
      return raster;
    },
  );
}

/** Read the land cover's trees into a mask's wanted 1 m blocks; answers how many blocks hold any. */
export async function drawSuburbCanopy(
  mask: { wanted: ReadonlySet<number>; blocks: Map<number, Uint8Array> },
  originX: number,
  originY: number,
): Promise<number> {
  const cover = await openImage(await landCoverPath());
  checkGrid("the EnviroAtlas land cover", cover, UTM_18N_EPSG, 1);
  const [coverX, coverY] = cover.getOrigin();
  for (const key of mask.wanted) {
    const blockRow = Math.floor(key / BLOCK_KEY_STRIDE);
    const blockColumn = key - blockRow * BLOCK_KEY_STRIDE;
    // The raster's origin is off the whole meters by a fraction of a cell.
    const left = Math.round(originX + blockColumn * BLOCK - coverX);
    const top = Math.round(coverY - (originY - blockRow * BLOCK));
    const [classes] = (await cover.readRasters({
      window: [left, top, left + BLOCK, top + BLOCK],
    })) as Uint8Array[];
    const block = classes.map((code) =>
      CANOPY_CLASSES.includes(code) ? 1 : 0,
    );
    if (block.includes(1)) {
      mask.blocks.set(key, block);
    }
  }
  return mask.blocks.size;
}
