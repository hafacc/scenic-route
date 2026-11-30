import type { Feature, FeatureCollection, LineString } from "geojson";
import type { ExpressionSpecification, LayerSpecification } from "maplibre-gl";
import { fetchData } from "../data/url";
import { FERRY_COLOR, HIGHWAY_COLOR } from "../overlays/colors";
import type { ThemeName } from "../theme/palette";
import { chainPaths } from "../tiles/chain";
import { roundedPath } from "../tiles/ferry-curve";
import { routeStyles } from "../tiles/ferry-routes";
import {
  decodeNames,
  laneRibbons,
  type Polyline,
  readPolyline,
} from "../tiles/polylines";
import type { Cursor } from "../tiles/varint";
import {
  densifyLanes,
  type LaneSpacing,
  laneFeatures,
  laneOffset,
  ribbonSense,
} from "./lanes";
import { glZoom } from "./zoom";

// Ferry crossings in lanes and highway nuisance lines, each one GeoJSON source of lines.

/** The two line overlays; each is its own source id. */
export type LineOverlayId = "ferries" | "highways";

// Shown from this tile zoom, as the worker images were.
const LINES_MIN_ZOOM = 10;
const LINE_WIDTH_PX = 2;
// Web Mercator ground resolution of a 256 px tile at z0 on the equator.
const EQUATOR_METERS_PER_PX = 156_543.033_92;

// Per HWAY class byte, a rough carriageway width in meters, so the line covers the road it marks.
const CLASS_WIDTH_M = [25, 20, 16, 13, 10, 8];
// Per class byte, the severity a v2 blob (no severity region) reads as; scripts/highways.ts CLASS_SEVERITY.
const V2_CLASS_SEVERITY = [1, 0.582, 0.249, 0.133, 0.086, 1];
// So a zoomed-out line stays visible rather than thinning to nothing.
const MIN_ROAD_WIDTH_PX = 1;
const MAX_ROAD_ZOOM = 20;
// Severity is drawn in four opacity levels, one layer each: a severity above the nth bound is drawn at
// level n + 1. Bounds and opacities are the length-weighted best four-level fit to the earlier 17
// even steps from 0.25 to 1, over NYC, SF and St. Louis.
const LEVEL_SEVERITY_BOUNDS = [5 / 32, 13 / 32, 25 / 32];
const LEVEL_OPACITY = [0.32, 0.44, 0.67, 1];
// Within one opacity level, narrowest first.
const CLASS_DRAW_ORDER = [4, 3, 2, 1, 5, 0];

// Routes sharing water share its track (68% within 60 m); the SI Ferry and St. George are 100+ m apart.
const LANE_CELL_M = 60;
// Long enough that a route joining a bundle changes lane over open water, not at a far-off vertex.
const LANE_BLEND_M = 400;
// Two 2 px strokes this far apart just touch; pinned at z14 it is 18 m, what Buttermilk Channel affords.
const FERRY_LANES: LaneSpacing = { spacingPx: 2.5, fullZoom: 14 };
// About 25 steps to a blend, so each sideways step is a tenth of a pixel.
const FERRY_STEP_M = LANE_BLEND_M / 25;

/** Decoded HWAY lines: one polyline per nuisance line, with its class and severity. */
export interface Highways {
  polylines: Polyline[];
  classes: Uint8Array;
  severities: Float32Array; // 0..1
}

/** Read HWAY, binfmt.rs read_highways' layout; each nuisance line is one open ring of its own polygon. */
export function decodeHighways(buffer: ArrayBuffer): Highways {
  const bytes = new Uint8Array(buffer);
  const view = new DataView(buffer);
  const format = view.getUint16(4, true);
  const count = view.getUint32(8, true);
  const originLng = view.getFloat64(16, true);
  const originLat = view.getFloat64(24, true);
  const scale = view.getFloat64(32, true);
  const cursor: Cursor = { offset: view.getUint16(6, true) };

  const polylines: Polyline[] = [];
  const recordOf: number[] = []; // which polygon record each polyline's ring came from
  for (let polygon = 0; polygon < count; polygon++) {
    const rings = view.getUint16(cursor.offset, true);
    cursor.offset += 2;
    for (let ring = 0; ring < rings; ring++) {
      const vertices = view.getUint32(cursor.offset, true);
      cursor.offset += 4;
      polylines.push(
        readPolyline(bytes, cursor, vertices, originLng, originLat, scale),
      );
      recordOf.push(polygon);
    }
  }

  // A cached older blob may meet fresh JS: v1 has no trailing bytes (all motorway), v2 no severities (its class's).
  const classes = new Uint8Array(polylines.length);
  const severities = new Float32Array(polylines.length).fill(1);
  const hasClasses = format >= 2 && cursor.offset + count <= bytes.length;
  const hasSeverities =
    format >= 3 && cursor.offset + 2 * count <= bytes.length;
  for (let line = 0; line < polylines.length; line++) {
    const record = recordOf[line];
    if (hasClasses) {
      const klass = bytes[cursor.offset + record];
      classes[line] = klass < CLASS_WIDTH_M.length ? klass : 0;
    }
    if (hasSeverities) {
      severities[line] = bytes[cursor.offset + count + record] / 255;
    } else if (hasClasses) {
      severities[line] = V2_CLASS_SEVERITY[classes[line]];
    }
  }
  return { polylines, classes, severities };
}

/** Decoded FERR crossings: one polyline per segment and the route each runs, null where unnamed. */
export interface Ferries {
  polylines: Polyline[];
  routes: (string | null)[];
}

/** Read FERR, binfmt.rs read_ferries' layout; a segment with no shape runs straight between its stops. */
export function decodeFerries(buffer: ArrayBuffer): Ferries {
  const bytes = new Uint8Array(buffer);
  const view = new DataView(buffer);
  const NO_GEOMETRY = 0xffffffff;
  const NO_ROUTE = 0xffff;
  const STOP_BYTES = 12;
  const SEGMENT_BYTES = 20;
  const headerBytes = view.getUint16(6, true);
  const stopCount = view.getUint32(8, true);
  const segmentCount = view.getUint32(12, true);
  const originLng = view.getFloat64(16, true);
  const originLat = view.getFloat64(24, true);
  const scale = view.getFloat64(32, true);
  const geometryOffset = view.getUint32(40, true);
  const names = decodeNames(view, bytes, view.getUint32(48, true));

  const stopTable = headerBytes;
  const stopLng = new Float64Array(stopCount);
  const stopLat = new Float64Array(stopCount);
  for (let stop = 0; stop < stopCount; stop++) {
    const record = stopTable + stop * STOP_BYTES;
    stopLng[stop] = originLng + view.getInt32(record, true) * scale;
    stopLat[stop] = originLat + view.getInt32(record + 4, true) * scale;
  }

  const segmentTable = stopTable + stopCount * STOP_BYTES;
  const polylines: Polyline[] = [];
  const routes: (string | null)[] = [];
  for (let segment = 0; segment < segmentCount; segment++) {
    const record = segmentTable + segment * SEGMENT_BYTES;
    const stopA = view.getUint32(record, true);
    const stopB = view.getUint32(record + 4, true);
    const geomOffset = view.getUint32(record + 12, true);
    const geomCount = view.getUint16(record + 16, true);
    const routeName = view.getUint16(record + 18, true);
    routes.push(routeName === NO_ROUTE ? null : (names[routeName] ?? null));
    if (geomOffset === NO_GEOMETRY) {
      polylines.push({
        lngs: Float64Array.of(stopLng[stopA], stopLng[stopB]),
        lats: Float64Array.of(stopLat[stopA], stopLat[stopB]),
      });
    } else {
      const cursor: Cursor = { offset: geometryOffset + geomOffset };
      polylines.push(
        readPolyline(bytes, cursor, geomCount, originLng, originLat, scale),
      );
    }
  }
  return { polylines, routes };
}

/** The latitude the ferries' lane grid is measured at. */
export function midLatitude(polylines: readonly Polyline[]): number {
  let sum = 0;
  for (const { lats } of polylines) {
    sum += lats[0];
  }
  return polylines.length ? sum / polylines.length : 0;
}

/** The properties a ferry feature carries: its route's color per theme and its lane. */
interface FerryProperties {
  "color-light": string;
  "color-dark": string;
}

/** One crossing's lanes: its route's color (null for the layer's) and laneRibbons' ribbon. */
interface FerryRibbon {
  color: string | null;
  lanes: Float64Array;
  normalX: Float64Array;
  normalY: Float64Array;
}

/** Each crossing's lane ribbon, index-aligned with the polylines. */
export function ferryRibbons({ polylines, routes }: Ferries): FerryRibbon[] {
  const styles = routeStyles(routes);
  return laneRibbons(
    polylines.map((polyline, index) => ({
      ...polyline,
      route: styles[index].route,
    })),
    {
      cellMeters: LANE_CELL_M,
      blendMeters: LANE_BLEND_M,
      latitude: midLatitude(polylines),
    },
  ).map((ribbon, index) => ({ color: styles[index].color, ...ribbon }));
}

/** The ferries as lane features: each crossing's corners rounded in ground units, then cut by lane. */
export function ferryFeatures(
  ferries: Ferries,
): FeatureCollection<LineString, FerryProperties> {
  const { polylines } = ferries;
  const latitude = midLatitude(polylines);
  const ribbons = ferryRibbons(ferries);
  const features = polylines.flatMap(({ lngs, lats }, index) => {
    const { color, lanes, normalX, normalY } = ribbons[index];
    const path = densifyLanes(lngs, lats, lanes, {
      shape: roundedPath,
      zoom: FERRY_LANES.fullZoom,
      cellMeters: LANE_CELL_M,
      stepMeters: FERRY_STEP_M,
      latitude,
    });
    return laneFeatures(path, ribbonSense(lngs, lats, normalX, normalY), {
      "color-light": color ?? FERRY_COLOR.light,
      "color-dark": color ?? FERRY_COLOR.dark,
    });
  });
  return { type: "FeatureCollection", features };
}

/** The properties a highway feature carries. */
interface HighwayProperties {
  // The road's width in px at tile zoom 0, doubling each zoom.
  "width-z0": number;
  // Which opacity level's layer draws it.
  level: number;
  // Faintest first, then narrowest first within an opacity level, as the canvas painted them.
  order: number;
}

// The coordinate grid the blob was quantized to, so pieces meeting at a node share its key exactly.
function nodeKey(lng: number, lat: number): string {
  return `${lng.toFixed(7)},${lat.toFixed(7)}`;
}

/**
 * The highways as line features: pieces of one class and severity chained end to end through the
 * nodes only they share, so a translucent line overlaps itself only at a fork.
 */
export function highwayFeatures({
  polylines,
  classes,
  severities,
}: Highways): FeatureCollection<LineString, HighwayProperties> {
  const groups = new Map<number, number[]>();
  for (let line = 0; line < polylines.length; line++) {
    if (severities[line] <= 0 || polylines[line].lngs.length < 2) {
      continue; // no penalty in routing, so nothing to show
    }
    const level = LEVEL_SEVERITY_BOUNDS.filter(
      (bound) => severities[line] > bound,
    ).length;
    const key =
      level * CLASS_DRAW_ORDER.length + CLASS_DRAW_ORDER.indexOf(classes[line]);
    const group = groups.get(key);
    if (group) {
      group.push(line);
    } else {
      groups.set(key, [line]);
    }
  }

  const features: Feature<LineString, HighwayProperties>[] = [];
  for (const [order, lines] of groups) {
    const level = Math.floor(order / CLASS_DRAW_ORDER.length);
    const klass = CLASS_DRAW_ORDER[order % CLASS_DRAW_ORDER.length];
    const nodes = new Map<string, number>();
    const node = (lng: number, lat: number): number => {
      const key = nodeKey(lng, lat);
      let id = nodes.get(key);
      if (id === undefined) {
        id = nodes.size;
        nodes.set(key, id);
      }
      return id;
    };
    const ended = lines.map((line) => {
      const { lngs, lats } = polylines[line];
      const last = lngs.length - 1;
      return {
        head: node(lngs[0], lats[0]),
        tail: node(lngs[last], lats[last]),
      };
    });
    for (const { steps } of chainPaths(ended)) {
      const coordinates: [number, number][] = [];
      for (const { path, reversed } of steps) {
        const { lngs, lats } = polylines[lines[path]];
        const count = lngs.length;
        // Each piece after the first starts on the node the last one ended on.
        for (let at = coordinates.length ? 1 : 0; at < count; at++) {
          const vertex = reversed ? count - 1 - at : at;
          coordinates.push([lngs[vertex], lats[vertex]]);
        }
      }
      const latitude = coordinates[Math.floor(coordinates.length / 2)][1];
      features.push({
        type: "Feature",
        geometry: { type: "LineString", coordinates },
        properties: {
          "width-z0":
            CLASS_WIDTH_M[klass] /
            (EQUATOR_METERS_PER_PX * Math.cos((latitude * Math.PI) / 180)),
          level,
          order,
        },
      });
    }
  }
  return { type: "FeatureCollection", features };
}

/**
 * A width in meters as px: base-2 between whole tile zooms, floored at `floorPx` at each one.
 *
 * `widthAtZ0` is the feature's px at tile zoom 0, so the px at tile zoom z is it times 2^z.
 */
export function groundWidth(
  widthAtZ0: ExpressionSpecification,
  floorPx: number,
  fromZoom: number,
  toZoom: number,
): ExpressionSpecification {
  const stops: unknown[] = [];
  for (let zoom = fromZoom; zoom <= toZoom; zoom++) {
    stops.push(glZoom(zoom), ["max", floorPx, ["*", widthAtZ0, 2 ** zoom]]);
  }
  return [
    "interpolate",
    ["exponential", 2],
    ["zoom"],
    ...stops,
  ] as ExpressionSpecification;
}

/** The ferry lanes' line layer. */
export function ferryLayer(theme: ThemeName): LayerSpecification {
  return {
    id: "ferries",
    type: "line",
    source: "ferries",
    minzoom: glZoom(LINES_MIN_ZOOM),
    layout: {
      visibility: "none",
      "line-cap": "round",
      "line-join": "round",
    },
    paint: {
      "line-color": ["get", `color-${theme}`],
      "line-width": LINE_WIDTH_PX,
      "line-offset": laneOffset(FERRY_LANES),
    },
  };
}

/** A highway opacity level's opacity. */
export function levelOpacity(level: number): number {
  return LEVEL_OPACITY[level];
}

const HIGHWAY_LEVELS = LEVEL_OPACITY.map((_, level) => level);

/** Each line overlay's layers, which turn on and off together. */
export const LINE_LAYERS: Record<LineOverlayId, readonly string[]> = {
  ferries: ["ferries"],
  highways: HIGHWAY_LEVELS.map((level) => `highways-${level}`),
};

/**
 * The highway nuisance lines, one layer per opacity level, faintest first: solid lines in a translucent
 * layer, so roads of one level that meet or cross composite once rather than darken.
 */
export function highwayLayers(theme: ThemeName): LayerSpecification[] {
  return HIGHWAY_LEVELS.map((level) => ({
    id: LINE_LAYERS.highways[level],
    type: "line",
    source: "highways",
    minzoom: glZoom(LINES_MIN_ZOOM),
    filter: ["==", ["get", "level"], level],
    layout: {
      visibility: "none",
      // Butt ends, so chained pieces that still meet end to end abut rather than overlap.
      "line-cap": "butt",
      "line-join": "round",
      "line-sort-key": ["get", "order"],
    },
    paint: {
      "line-color": HIGHWAY_COLOR[theme],
      "line-layer-opacity": levelOpacity(level),
      "line-width": groundWidth(
        ["get", "width-z0"],
        MIN_ROAD_WIDTH_PX,
        LINES_MIN_ZOOM,
        MAX_ROAD_ZOOM,
      ),
    },
  }));
}

const loaded = new Map<string, Promise<FeatureCollection>>();

/** Fetch a line overlay's blob and build its features, once per URL while it keeps succeeding. */
export function loadLineFeatures(
  url: string,
  format: "ferr" | "hway",
): Promise<FeatureCollection> {
  const pending = loaded.get(url);
  if (pending) {
    return pending;
  } else {
    const request = fetchData(url)
      .then(async (response) => {
        if (!response.ok) {
          throw new Error(`${url}: ${response.status} ${response.statusText}`);
        }
        const buffer = await response.arrayBuffer();
        return format === "ferr"
          ? ferryFeatures(decodeFerries(buffer))
          : highwayFeatures(decodeHighways(buffer));
      })
      .catch((error: unknown) => {
        loaded.delete(url);
        throw error;
      });
    loaded.set(url, request);
    return request;
  }
}
