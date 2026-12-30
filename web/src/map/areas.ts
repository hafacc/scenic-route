import type {
  Feature,
  FeatureCollection,
  MultiPolygon,
  Polygon,
  Position,
} from "geojson";
import type { LayerSpecification } from "maplibre-gl";
import { xor } from "polygon-clipping";
import { fetchData } from "../data/url";
import { HISTORIC_COLOR, INDUSTRIAL_COLOR } from "../overlays/colors";
import type { ThemeName } from "../theme/palette";
import { type Polyline, readPolyline } from "../tiles/polylines";
import type { Cursor } from "../tiles/varint";
import { glZoom } from "./zoom";

// Historic districts and industrial lots, each one GeoJSON source of filled polygons.

/** The two area overlays; each is its own source id. */
export type AreaOverlayId = "historic" | "industrial";

/** The outline layer drawn over the historic districts' fill. */
const HISTORIC_OUTLINE_LAYER = "historic-outline";

/** Each area overlay's layers, which turn on and off together. */
export const AREA_LAYERS: Record<AreaOverlayId, readonly string[]> = {
  historic: ["historic", HISTORIC_OUTLINE_LAYER],
  industrial: ["industrial"],
};

// Shown from this tile zoom, as the worker images were.
const AREAS_MIN_ZOOM = 11;
// Streets and buildings under an area read through; a layer opacity, so areas that overlap do not darken.
const FILL_OPACITY = 0.45;
const OUTLINE_WIDTH_PX = 1;

/** Read the encodePolygons layout (scripts/geometry.ts): per polygon, its rings, filled even-odd. */
export function decodePolygons(buffer: ArrayBuffer): Polyline[][] {
  const bytes = new Uint8Array(buffer);
  const view = new DataView(buffer);
  const count = view.getUint32(8, true);
  const originLng = view.getFloat64(16, true);
  const originLat = view.getFloat64(24, true);
  const scale = view.getFloat64(32, true);
  const cursor: Cursor = { offset: view.getUint16(6, true) };

  const polygons: Polyline[][] = [];
  for (let polygon = 0; polygon < count; polygon++) {
    const ringCount = view.getUint16(cursor.offset, true);
    cursor.offset += 2;
    const rings: Polyline[] = [];
    for (let ring = 0; ring < ringCount; ring++) {
      const vertices = view.getUint32(cursor.offset, true);
      cursor.offset += 4;
      rings.push(
        readPolyline(bytes, cursor, vertices, originLng, originLat, scale),
      );
    }
    polygons.push(rings);
  }
  return polygons;
}

function closedRing({ lngs, lats }: Polyline): [number, number][] {
  const ring: [number, number][] = [];
  for (let vertex = 0; vertex < lngs.length; vertex++) {
    ring.push([lngs[vertex], lats[vertex]]);
  }
  const [firstLng, firstLat] = ring[0];
  const [lastLng, lastLat] = ring[ring.length - 1];
  if (firstLng !== lastLng || firstLat !== lastLat) {
    ring.push([firstLng, firstLat]);
  }
  return ring;
}

function signedArea(ring: readonly Position[]): number {
  let doubled = 0;
  for (let vertex = 0; vertex + 1 < ring.length; vertex++) {
    const [lngA, latA] = ring[vertex];
    const [lngB, latB] = ring[vertex + 1];
    doubled += lngA * latB - lngB * latA;
  }
  return doubled / 2;
}

/**
 * One even-odd polygon as GeoJSON, outer rings counterclockwise and holes clockwise.
 *
 * MapLibre tells holes from outer rings by winding, which the blobs do not keep consistent.
 */
function areaGeometry(rings: readonly Polyline[]): Polygon | MultiPolygon {
  const closed = rings.filter((ring) => ring.lngs.length >= 3).map(closedRing);
  if (closed.length === 1) {
    const [ring] = closed;
    return {
      type: "Polygon",
      coordinates: [signedArea(ring) < 0 ? ring.toReversed() : ring],
    };
  } else {
    // An exclusive-or of the rings is the even-odd fill, already split into outers and holes.
    const [first, ...rest] = closed.map((ring) => [ring]);
    return { type: "MultiPolygon", coordinates: xor(first, ...rest) };
  }
}

/** The polygons as one feature apiece. */
export function areaFeatures(
  polygons: readonly Polyline[][],
): FeatureCollection<Polygon | MultiPolygon> {
  const features: Feature<Polygon | MultiPolygon>[] = [];
  for (const rings of polygons) {
    if (rings.some((ring) => ring.lngs.length >= 3)) {
      features.push({
        type: "Feature",
        geometry: areaGeometry(rings),
        properties: {},
      });
    }
  }
  return { type: "FeatureCollection", features };
}

/** The historic districts' fill and its outline, which stands in for the old soft edge. */
export function historicLayers(theme: ThemeName): LayerSpecification[] {
  return [
    {
      id: "historic",
      type: "fill",
      source: "historic",
      minzoom: glZoom(AREAS_MIN_ZOOM),
      layout: { visibility: "none" },
      paint: {
        "fill-color": HISTORIC_COLOR[theme],
        "fill-layer-opacity": FILL_OPACITY,
      },
    },
    {
      id: HISTORIC_OUTLINE_LAYER,
      type: "line",
      source: "historic",
      minzoom: glZoom(AREAS_MIN_ZOOM),
      layout: { visibility: "none", "line-join": "round" },
      paint: {
        "line-color": HISTORIC_COLOR[theme],
        "line-layer-opacity": FILL_OPACITY,
        "line-width": OUTLINE_WIDTH_PX,
      },
    },
  ];
}

/** The industrial lots' fill. */
export function industrialLayer(theme: ThemeName): LayerSpecification {
  return {
    id: "industrial",
    type: "fill",
    source: "industrial",
    minzoom: glZoom(AREAS_MIN_ZOOM),
    layout: { visibility: "none" },
    paint: {
      // Antialiased edges are half covered, so two lots sharing one would leave a lighter seam.
      "fill-antialias": false,
      "fill-color": INDUSTRIAL_COLOR[theme],
      "fill-layer-opacity": FILL_OPACITY,
    },
  };
}

const loaded = new Map<string, Promise<FeatureCollection>>();

/** Fetch an area overlay's blob and build its features, once per URL while it keeps succeeding. */
export function loadAreaFeatures(url: string): Promise<FeatureCollection> {
  const pending = loaded.get(url);
  if (pending) {
    return pending;
  } else {
    const request = fetchData(url)
      .then(async (response) => {
        if (!response.ok) {
          throw new Error(`${url}: ${response.status} ${response.statusText}`);
        }
        return areaFeatures(decodePolygons(await response.arrayBuffer()));
      })
      .catch((error: unknown) => {
        loaded.delete(url);
        throw error;
      });
    loaded.set(url, request);
    return request;
  }
}
