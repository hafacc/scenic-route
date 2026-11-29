import type {
  LayerSpecification,
  SourceSpecification,
  StyleSpecification,
} from "maplibre-gl";
import { FLAVORS } from "../basemap/flavor";
import {
  BASEMAP_ATTRIBUTION,
  BASEMAP_MAX_DATA_ZOOM,
  BASEMAP_URL,
} from "../basemap/layer";
import { BASEMAP_SOURCE, basemapLayers } from "../basemap/rules";
import type { ThemeName } from "../theme/palette";
import { GLYPHS_URL, tileTemplate } from "../tiles/source";
import { STROKE_MIN_ZOOM } from "../tiles/tree-cover";
import { historicLayers, industrialLayer } from "./areas";
import { ferryLayer, highwayLayers } from "./lines";
import { POINT_OVERLAYS, pointDotLayer, pointNameLayer } from "./points";
import { ROUTE_SOURCE, routeLayers } from "./route";
import {
  STATION_SOURCE,
  stationMarkerLayers,
  stationNameLayers,
} from "./stations";
import { SUBWAY_LINES, subwayLineLayer } from "./subway-lines";
import { glZoom } from "./zoom";

// The whole map as one style: basemap ground, every overlay (hidden until turned on), then names.

/** The deepest tile zoom the map reaches. */
export const MAX_TILE_ZOOM = 20;

// The pyramids' coarsest baked level: further out a wash is not drawn.
const PYRAMID_MIN_ZOOM = 9;
// Raster sources pick their level by rounding, so a pyramid hands over to strokes half a level early.
const STROKE_HANDOFF_ZOOM = STROKE_MIN_ZOOM - 0.5;
// From here the live tree dots join the genus wash, which steps back a little behind them.
const DOTS_ZOOM = 15;
const WASH_UNDER_DOTS = 0.85;

/** How long shade takes to cross-fade from one sun position to the next. */
export const SHADE_FADE_MS = 300;

/** One worker-drawn overlay image: a `scenic://` raster source and the layer showing it. */
interface ImageOverlay {
  source: string;
  // Tile zooms: the layer shows from `minZoom` and hides from `maxZoom`.
  minZoom?: number;
  maxZoom?: number;
  // Coarsest tile level the source is asked for.
  sourceMinZoom?: number;
  opacity?: number | unknown[];
  fadeMs?: number;
}

/**
 * Every worker-drawn overlay, bottom to top.
 *
 * Sources and layers share an id. A layer component turns its own on with `setLayersVisible`.
 */
const IMAGE_OVERLAYS: readonly ImageOverlay[] = [
  { source: "elevation", sourceMinZoom: PYRAMID_MIN_ZOOM },
  { source: "canopy", sourceMinZoom: PYRAMID_MIN_ZOOM },
  {
    source: "genus",
    sourceMinZoom: PYRAMID_MIN_ZOOM,
    opacity: ["step", ["zoom"], 1, glZoom(DOTS_ZOOM), WASH_UNDER_DOTS],
  },
  { source: "pollen", sourceMinZoom: PYRAMID_MIN_ZOOM },
  { source: "street-score", minZoom: 13 },
  { source: "tree-dots", minZoom: DOTS_ZOOM },
  { source: "shade-a", minZoom: 10, opacity: 0, fadeMs: SHADE_FADE_MS },
  { source: "shade-b", minZoom: 10, opacity: 0, fadeMs: SHADE_FADE_MS },
  { source: "commercial", minZoom: 10 },
  {
    source: "tree-cover-pyramid",
    sourceMinZoom: PYRAMID_MIN_ZOOM,
    maxZoom: STROKE_HANDOFF_ZOOM,
  },
  {
    source: "tree-cover",
    minZoom: STROKE_HANDOFF_ZOOM,
    sourceMinZoom: STROKE_MIN_ZOOM,
  },
  { source: "sheds", minZoom: 11 },
  {
    source: "walks-heat",
    sourceMinZoom: PYRAMID_MIN_ZOOM,
    maxZoom: STROKE_HANDOFF_ZOOM,
  },
  ...[0, 1, 2].map((band) => ({
    source: `walks-${band}`,
    minZoom: STROKE_HANDOFF_ZOOM,
    sourceMinZoom: STROKE_MIN_ZOOM,
  })),
];

// The areas sit just above the tree dots, under shade and every finer layer.
const AREAS_ABOVE =
  IMAGE_OVERLAYS.findIndex(({ source }) => source === "tree-dots") + 1;

function imageSource({
  source,
  minZoom,
  sourceMinZoom,
}: ImageOverlay): SourceSpecification {
  return {
    type: "raster",
    tiles: [tileTemplate(source)],
    // 256 px tiles, so a source's tile level is the app's own tile zoom.
    tileSize: 256,
    minzoom: Math.floor(sourceMinZoom ?? minZoom ?? 0),
    // Never stretched by MapLibre: the worker magnifies deeper tiles across their edges itself.
    maxzoom: MAX_TILE_ZOOM,
  };
}

function imageLayer(overlay: ImageOverlay): LayerSpecification {
  const { source, minZoom, maxZoom, opacity, fadeMs } = overlay;
  return {
    id: source,
    type: "raster",
    source,
    ...(minZoom === undefined ? {} : { minzoom: glZoom(minZoom) }),
    ...(maxZoom === undefined ? {} : { maxzoom: glZoom(maxZoom) }),
    layout: { visibility: "none" },
    paint: {
      ...(opacity === undefined ? {} : { "raster-opacity": opacity }),
      ...(fadeMs === undefined
        ? {}
        : { "raster-opacity-transition": { duration: fadeMs, delay: 0 } }),
    },
  } as LayerSpecification;
}

/** Whether a basemap layer draws names, which sit above every overlay. */
function isNameLayer(layer: LayerSpecification): boolean {
  return layer.type === "symbol";
}

/**
 * The map's style for one theme.
 *
 * Basemap ground first, then every overlay in stacking order, then the route, then the basemap's names,
 * so neither a wash nor the route hides a street name, then the overlays' names. Overlays start
 * hidden. The two themes differ in paint values only, so a flip is applied with `setPaintProperty`
 * rather than a new style.
 */
export function mapStyle(theme: ThemeName): StyleSpecification {
  const basemap = basemapLayers(FLAVORS[theme]);
  const sources: Record<string, SourceSpecification> = {
    [BASEMAP_SOURCE]: {
      type: "vector",
      tiles: [BASEMAP_URL],
      maxzoom: BASEMAP_MAX_DATA_ZOOM,
      attribution: BASEMAP_ATTRIBUTION,
    },
  };
  for (const overlay of IMAGE_OVERLAYS) {
    sources[overlay.source] = imageSource(overlay);
  }
  for (const id of [
    "historic",
    "highways",
    ...POINT_OVERLAYS.map((overlay) => overlay.id),
    STATION_SOURCE,
    ROUTE_SOURCE,
  ]) {
    sources[id] = {
      type: "geojson",
      data: { type: "FeatureCollection", features: [] },
    };
  }
  // Lanes are offset along MapLibre's own normals, which simplifying would bend; simplifying one
  // lot drops a corner its neighbor keeps, which opens a sliver between them.
  for (const id of ["ferries", SUBWAY_LINES, "industrial"]) {
    sources[id] = {
      type: "geojson",
      data: { type: "FeatureCollection", features: [] },
      tolerance: 0,
    };
  }
  return {
    version: 8,
    glyphs: GLYPHS_URL,
    sources,
    layers: [
      ...basemap.filter((layer) => !isNameLayer(layer)),
      ...IMAGE_OVERLAYS.slice(0, AREAS_ABOVE).map(imageLayer),
      ...historicLayers(theme),
      industrialLayer(theme),
      ...IMAGE_OVERLAYS.slice(AREAS_ABOVE).map(imageLayer),
      ferryLayer(theme),
      ...highwayLayers(theme),
      subwayLineLayer(theme),
      ...stationMarkerLayers(theme),
      ...POINT_OVERLAYS.map((overlay) => pointDotLayer(overlay, theme)),
      ...routeLayers(),
      ...basemap.filter(isNameLayer),
      ...POINT_OVERLAYS.map((overlay) => pointNameLayer(overlay, theme)),
      ...stationNameLayers(theme),
    ],
  };
}

/** One paint value a theme flip sets. */
interface PaintChange {
  layer: string;
  property: string;
  value: unknown;
}

/** The paint values that differ between two styles, read from `to`. */
export function paintChanges(
  from: StyleSpecification,
  to: StyleSpecification,
): PaintChange[] {
  const before = new Map(from.layers.map((layer) => [layer.id, layer]));
  const changes: PaintChange[] = [];
  for (const layer of to.layers) {
    const old = (before.get(layer.id)?.paint ?? {}) as Record<string, unknown>;
    const paint = (layer.paint ?? {}) as Record<string, unknown>;
    for (const property of new Set([
      ...Object.keys(old),
      ...Object.keys(paint),
    ])) {
      if (JSON.stringify(old[property]) !== JSON.stringify(paint[property])) {
        changes.push({ layer: layer.id, property, value: paint[property] });
      }
    }
  }
  return changes;
}
