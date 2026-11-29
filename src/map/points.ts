import type { Feature, FeatureCollection, Point } from "geojson";
import type { ExpressionSpecification, LayerSpecification } from "maplibre-gl";
import { fetchData } from "../data/url";
import {
  ART_COLOR,
  LANDMARK_COLOR,
  LANDMARK_TEXT_COLOR,
  LEGACY_COLOR,
  LEGACY_TEXT_COLOR,
} from "../overlays/colors";
import type { ThemeName } from "../theme/palette";
import { type Cursor, readVarint } from "../tiles/varint";
import {
  NAME_GAP_PX,
  nameEms,
  nameLayout,
  namePaint,
  shownName,
} from "./names";
import { glZoom } from "./zoom";

// Landmarks, art and old businesses: a few thousand named points each, one GeoJSON source apiece.

/** The overlays drawn as named points. */
export type PointOverlayId = "legacy" | "landmarks" | "art";

/** One point overlay: where its blob lives and how its dots and names look. */
interface PointOverlay {
  id: PointOverlayId;
  dir: string; // blob at <dir>/<city>.bin
  magic: string; // 4-byte magic, e.g. "LMRK"
  color: Record<ThemeName, string>; // dot fill
  labelColor: Record<ThemeName, string>; // name fill
  // Landmarks name above their dot and art below, so a co-located pair is both named.
  side: "above" | "below";
}

/** Every point overlay, bottom to top. */
export const POINT_OVERLAYS: readonly PointOverlay[] = [
  {
    id: "legacy",
    dir: "legacy",
    magic: "LGCY",
    color: LEGACY_COLOR,
    labelColor: LEGACY_TEXT_COLOR,
    side: "above",
  },
  {
    id: "landmarks",
    dir: "landmarks",
    magic: "LMRK",
    color: LANDMARK_COLOR,
    labelColor: LANDMARK_TEXT_COLOR,
    side: "above",
  },
  {
    id: "art",
    dir: "art",
    magic: "ARTW",
    color: ART_COLOR,
    labelColor: ART_COLOR,
    side: "below",
  },
];

// Tile zooms: dots from the first, names from the second.
const DOT_MIN_ZOOM = 11;
const NAME_MIN_ZOOM = 16;
// The dot grows from its base size at GROWTH_ZOOM by GROWTH_PX a zoom up to its largest.
const BASE_RADIUS_PX = 3.5;
const MAX_RADIUS_PX = 7;
const GROWTH_ZOOM = 14;
const GROWTH_PX = 0.6;
const FULL_ZOOM = GROWTH_ZOOM + (MAX_RADIUS_PX - BASE_RADIUS_PX) / GROWTH_PX;
const OUTLINE_PX = 1;
const OUTLINE_COLOR = "rgba(20, 20, 20, 0.4)";

/** A point overlay's dot layer id; its source shares the overlay's id. */
export function pointLayerId(overlay: PointOverlayId): string {
  return overlay;
}

/** A point overlay's name layer id. */
export function pointNameLayerId(overlay: PointOverlayId): string {
  return `${overlay}-names`;
}

/** Decoded points: positions and names, "" where the source named none. */
export interface Points {
  lngs: Float64Array;
  lats: Float64Array;
  names: string[];
}

/** Read the shared point layout (LMRK / ARTW / LGCY), mirroring crates/tiler/src/binfmt.rs read_points. */
export function decodePoints(buffer: ArrayBuffer, magic: string): Points {
  const bytes = new Uint8Array(buffer);
  const view = new DataView(buffer);
  const found = String.fromCharCode(bytes[0], bytes[1], bytes[2], bytes[3]);
  if (found !== magic) {
    throw new Error(`not a ${magic} point blob`);
  }
  const count = view.getUint32(8, true);
  const originLng = view.getFloat64(16, true);
  const originLat = view.getFloat64(24, true);
  const scale = view.getFloat64(32, true);
  const cursor: Cursor = { offset: view.getUint16(6, true) };

  const lngs = new Float64Array(count);
  const lats = new Float64Array(count);
  let quantizedX = 0;
  let quantizedY = 0;
  for (let point = 0; point < count; point++) {
    quantizedX += readVarint(bytes, cursor);
    quantizedY += readVarint(bytes, cursor);
    lngs[point] = originLng + quantizedX * scale;
    lats[point] = originLat + quantizedY * scale;
  }
  // The trailing name blob: per point, a u16 UTF-8 length then its bytes.
  const decoder = new TextDecoder();
  const names: string[] = new Array(count);
  for (let point = 0; point < count; point++) {
    const length = view.getUint16(cursor.offset, true);
    cursor.offset += 2;
    names[point] = decoder.decode(
      bytes.subarray(cursor.offset, cursor.offset + length),
    );
    cursor.offset += length;
  }
  return { lngs, lats, names };
}

const loaded = new Map<string, Promise<Points>>();

/** Fetch and decode a point blob, once per URL while it keeps succeeding. */
export function loadPoints(url: string, magic: string): Promise<Points> {
  const pending = loaded.get(url);
  if (pending) {
    return pending;
  } else {
    const request = fetchData(url)
      .then(async (response) => {
        if (!response.ok) {
          throw new Error(`${url}: ${response.status} ${response.statusText}`);
        }
        return decodePoints(await response.arrayBuffer(), magic);
      })
      .catch((error: unknown) => {
        loaded.delete(url);
        throw error;
      });
    loaded.set(url, request);
    return request;
  }
}

/** The properties a point feature carries: its shown name and its place in the file. */
interface PointProperties {
  name: string;
  rank: number;
}

/** A point overlay's source data; file order is the order names are offered a place. */
export function pointFeatures({
  lngs,
  lats,
  names,
}: Points): FeatureCollection<Point, PointProperties> {
  const features: Feature<Point, PointProperties>[] = [];
  for (let point = 0; point < lngs.length; point++) {
    features.push({
      type: "Feature",
      geometry: { type: "Point", coordinates: [lngs[point], lats[point]] },
      properties: { name: shownName(names[point]), rank: point },
    });
  }
  return { type: "FeatureCollection", features };
}

// A zoom ramp of the dot's radius plus `extra`, linear from its base size to its cap.
function byRadius(
  extra: number,
  value: (radius: number) => unknown,
): ExpressionSpecification {
  return [
    "interpolate",
    ["linear"],
    ["zoom"],
    glZoom(GROWTH_ZOOM),
    value(BASE_RADIUS_PX + extra),
    glZoom(FULL_ZOOM),
    value(MAX_RADIUS_PX + extra),
  ] as ExpressionSpecification;
}

/** A point overlay's dot: the old canvas dot, whose 1 px outline straddled its edge. */
export function pointDotLayer(
  { id, color }: PointOverlay,
  theme: ThemeName,
): LayerSpecification {
  return {
    id: pointLayerId(id),
    type: "circle",
    source: id,
    minzoom: glZoom(DOT_MIN_ZOOM),
    layout: { visibility: "none" },
    paint: {
      "circle-color": color[theme],
      "circle-radius": byRadius(-OUTLINE_PX / 2, (radius) => radius),
      "circle-stroke-width": OUTLINE_PX,
      "circle-stroke-color": OUTLINE_COLOR,
    },
  };
}

/** A point overlay's names, set beside the dot on the overlay's side. */
export function pointNameLayer(
  { id, labelColor, side }: PointOverlay,
  theme: ThemeName,
): LayerSpecification {
  return {
    id: pointNameLayerId(id),
    type: "symbol",
    source: id,
    minzoom: glZoom(NAME_MIN_ZOOM),
    layout: {
      visibility: "none",
      ...nameLayout(
        side,
        byRadius(0, (radius) => [
          "literal",
          [nameEms(radius + NAME_GAP_PX), nameEms(radius)],
        ]),
      ),
      "symbol-sort-key": ["get", "rank"],
    },
    paint: namePaint(labelColor[theme], theme),
  } as LayerSpecification;
}
