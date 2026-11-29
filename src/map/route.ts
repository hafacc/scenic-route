import type {
  Feature,
  FeatureCollection,
  LineString,
  MultiLineString,
} from "geojson";
import type { LayerSpecification } from "maplibre-gl";
import { FERRY_COLOR } from "../overlays/colors";
import { lineColor } from "../overlays/line-colors";
import type { DrawStep } from "../routing/route-drawing";
import type { ThemeName } from "../theme/palette";
import { glZoom } from "./zoom";

// The planned route as map layers: one GeoJSON source, its look set by the layers below.

/** The route's GeoJSON source and the prefix of its layers. */
export const ROUTE_SOURCE = "route";

/** The near-invisible wide line over each alternative that takes its taps and hover. */
export const ROUTE_HIT_LAYER = "route-hit";

// A neutral slate core in a white casing reads over any overlay.
const WIDTH_AT_Z16 = 4.5;
const WIDTH_PER_ZOOM = 1.3;
const MIN_WIDTH = 2.5;
// The white halo, about 1.5 px each side.
const CASING_EXTRA = 3;
const CASING_COLOR = "#ffffff";
const CONNECTOR_COLOR = "#94a3b8"; // slate-400
const CONNECTOR_WIDTH = 2;
// SVG's "4 5" at width 2, in widths.
const CONNECTOR_DASH = [2, 2.5];
// A change inside a complex: a thinner dashed line in the route's color, never the street walk's.
const TRANSFER_WIDTH = 0.6;
// Dash and gap, in transfer line widths.
const TRANSFER_DASH = 2;
// A full-strength badge over a faint line would read as highlighted. Faint as a whole layer, so
// alternatives sharing a street do not darken there.
const ALT_WIDTH = 0.7;
const ALT_ALPHA = 0.35;
// A stroke has to be painted to receive a tap, hence the near-zero opacity.
const TAP_WIDTH = 18;
const TAP_OPACITY = 0.01;
const TAP_VERTICES = 400;
// Tile zoom at which the zoom-grown width reaches its floor.
const MIN_WIDTH_ZOOM =
  16 + Math.log(MIN_WIDTH / WIDTH_AT_Z16) / Math.log(WIDTH_PER_ZOOM);
const DEEPEST_ZOOM = 20;

/** The route slate. */
export const ROUTE_COLOR = "#334155"; // slate-700

/** One route to draw: the chosen one, or an alternative drawn faint and thin. */
export interface RouteBand {
  steps: readonly DrawStep[];
  color: string;
  selected: boolean;
}

/** A route that takes taps: an alternative's path and its index in the list. */
export interface RouteHit {
  lats: ArrayLike<number>;
  lngs: ArrayLike<number>;
  index: number;
  color: string;
}

type Kind = "line" | "transfer" | "connector" | "hit";

interface RouteProperties {
  kind: Kind;
  band: "selected" | "alt";
  color: string;
  index: number;
}

// The route's width at a tile zoom, in px, before any scale.
function widthAt(zoom: number): number {
  return Math.max(MIN_WIDTH, WIDTH_AT_Z16 * WIDTH_PER_ZOOM ** (zoom - 16));
}

// Whole-level stops, since the casing's fixed extra is not itself exponential.
function stopZooms(): number[] {
  const zooms = [MIN_WIDTH_ZOOM];
  for (let zoom = Math.ceil(MIN_WIDTH_ZOOM); zoom <= DEEPEST_ZOOM; zoom++) {
    zooms.push(zoom);
  }
  return zooms;
}

/** `scale x width(zoom) + extra` as a zoom expression, where width is `4.5 x 1.3^(z - 16)`, floored. */
export function routeWidth(scale: number, extra = 0): unknown[] {
  return [
    "interpolate",
    ["exponential", WIDTH_PER_ZOOM],
    ["zoom"],
    ...stopZooms().flatMap((zoom) => [
      glZoom(zoom),
      scale * widthAt(zoom) + extra,
    ]),
  ];
}

// A casing's dash, in casing widths, so its dashes cover the line's own.
function casingDash(scale: number): unknown[] {
  const ratioAt = (zoom: number): number => {
    const width = scale * TRANSFER_WIDTH * widthAt(zoom);
    return (width * TRANSFER_DASH) / (width + CASING_EXTRA);
  };
  const zooms = stopZooms();
  const first = ratioAt(zooms[0]);
  return [
    "step",
    ["zoom"],
    ["literal", [first, first]],
    ...zooms.slice(1).flatMap((zoom) => {
      const ratio = ratioAt(zoom);
      return [glZoom(zoom), ["literal", [ratio, ratio]]];
    }),
  ];
}

const isKind = (kind: Kind, band?: "selected" | "alt"): unknown[] => {
  const kindMatch = ["==", ["get", "kind"], kind];
  if (band === undefined) {
    return kindMatch;
  } else {
    return ["all", kindMatch, ["==", ["get", "band"], band]];
  }
};

const ROUND = { "line-cap": "round", "line-join": "round" } as const;

function bandLayers(band: "selected" | "alt"): LayerSpecification[] {
  const scale = band === "alt" ? ALT_WIDTH : 1;
  const opacity = band === "alt" ? ALT_ALPHA : 1;
  const prefix = band === "alt" ? `${ROUTE_SOURCE}-alt` : ROUTE_SOURCE;
  const transferScale = scale * TRANSFER_WIDTH;
  return [
    {
      id: `${prefix}-casing`,
      type: "line",
      source: ROUTE_SOURCE,
      filter: isKind("line", band),
      layout: ROUND,
      paint: {
        "line-color": CASING_COLOR,
        "line-width": routeWidth(scale, CASING_EXTRA),
        "line-layer-opacity": opacity,
      },
    },
    {
      id: `${prefix}-line`,
      type: "line",
      source: ROUTE_SOURCE,
      filter: isKind("line", band),
      layout: ROUND,
      paint: {
        "line-color": ["get", "color"],
        "line-width": routeWidth(scale),
        "line-layer-opacity": opacity,
      },
    },
    {
      id: `${prefix}-transfer-casing`,
      type: "line",
      source: ROUTE_SOURCE,
      filter: isKind("transfer", band),
      layout: ROUND,
      paint: {
        "line-color": CASING_COLOR,
        "line-width": routeWidth(transferScale, CASING_EXTRA),
        "line-layer-opacity": opacity,
        "line-dasharray": casingDash(scale),
      },
    },
    {
      id: `${prefix}-transfer-line`,
      type: "line",
      source: ROUTE_SOURCE,
      filter: isKind("transfer", band),
      layout: ROUND,
      paint: {
        "line-color": ["get", "color"],
        "line-width": routeWidth(transferScale),
        "line-layer-opacity": opacity,
        "line-dasharray": [TRANSFER_DASH, TRANSFER_DASH],
      },
    },
  ] as LayerSpecification[];
}

/** The route's layers, bottom to top: connector, alternatives, the chosen route, then the tap lines. */
export function routeLayers(): LayerSpecification[] {
  return [
    {
      id: `${ROUTE_SOURCE}-connector`,
      type: "line",
      source: ROUTE_SOURCE,
      filter: isKind("connector"),
      layout: ROUND,
      paint: {
        "line-color": CONNECTOR_COLOR,
        "line-width": CONNECTOR_WIDTH,
        "line-dasharray": CONNECTOR_DASH,
      },
    },
    ...bandLayers("alt"),
    ...bandLayers("selected"),
    {
      id: ROUTE_HIT_LAYER,
      type: "line",
      source: ROUTE_SOURCE,
      filter: isKind("hit"),
      layout: ROUND,
      paint: {
        "line-color": ["get", "color"],
        "line-width": TAP_WIDTH,
        "line-opacity": TAP_OPACITY,
      },
    },
  ] as LayerSpecification[];
}

// Ferries and rides take their own colors; walks and transfers the band's.
function stepColor(step: DrawStep, band: RouteBand, theme: ThemeName): string {
  if (step.mode === "walk" || step.mode === "transfer") {
    return band.color;
  } else if (step.mode === "ferry") {
    return FERRY_COLOR[theme];
  } else {
    return lineColor(step.mode.color, theme);
  }
}

function line(
  coordinates: number[][][],
  properties: RouteProperties,
): Feature<MultiLineString, RouteProperties> {
  return {
    type: "Feature",
    geometry: { type: "MultiLineString", coordinates },
    properties,
  };
}

// Thinned to a few hundred vertices, since this is hit-testing, not drawing.
function thinned(lats: ArrayLike<number>, lngs: ArrayLike<number>): number[][] {
  const stride = Math.max(1, Math.ceil(lats.length / TAP_VERTICES));
  const positions: number[][] = [];
  for (let vertex = 0; vertex < lats.length; vertex += stride) {
    positions.push([lngs[vertex], lats[vertex]]);
  }
  const last = lats.length - 1;
  if (last >= 0) {
    positions.push([lngs[last], lats[last]]);
  }
  return positions;
}

/**
 * The route source's features: each band's pieces merged per color, so one line ridden is cased
 * and stroked whole; the connector from the asked-for point to the street; and one tap line per hit.
 */
export function routeFeatures(
  bands: readonly RouteBand[],
  connector: {
    from: { lat: number; lng: number };
    to: { lat: number; lng: number };
  } | null,
  hits: readonly RouteHit[],
  theme: ThemeName,
): FeatureCollection<LineString | MultiLineString, RouteProperties> {
  const features: Feature<LineString | MultiLineString, RouteProperties>[] = [];
  if (connector) {
    const { from, to } = connector;
    features.push({
      type: "Feature",
      geometry: {
        type: "LineString",
        coordinates: [
          [from.lng, from.lat],
          [to.lng, to.lat],
        ],
      },
      properties: { kind: "connector", band: "selected", color: "", index: -1 },
    });
  }
  for (const band of bands) {
    const pieces = new Map<
      string,
      { kind: Kind; color: string; lines: number[][][] }
    >();
    for (const step of band.steps) {
      const kind: Kind = step.mode === "transfer" ? "transfer" : "line";
      const color = stepColor(step, band, theme);
      const key = `${kind} ${color}`;
      const piece = pieces.get(key) ?? { kind, color, lines: [] };
      pieces.set(key, piece);
      const coordinates: number[][] = [];
      for (let vertex = 0; vertex < step.lngs.length; vertex++) {
        coordinates.push([step.lngs[vertex], step.lats[vertex]]);
      }
      piece.lines.push(coordinates);
    }
    for (const { kind, color, lines } of pieces.values()) {
      features.push(
        line(lines, {
          kind,
          band: band.selected ? "selected" : "alt",
          color,
          index: -1,
        }),
      );
    }
  }
  for (const { lats, lngs, index, color } of hits) {
    features.push({
      type: "Feature",
      geometry: { type: "LineString", coordinates: thinned(lats, lngs) },
      properties: { kind: "hit", band: "alt", color, index },
    });
  }
  return { type: "FeatureCollection", features };
}
