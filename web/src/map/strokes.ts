import type {
  ExpressionSpecification,
  LayerSpecification,
  LineLayerSpecification,
  Map as MapLibreMap,
} from "maplibre-gl";
import { SHED_COLOR, TREE_COVER_COLOR, WALK_COLOR } from "../overlays/colors";
import { SHED_OPACITY } from "../overlays/shelter";
import type { ThemeName } from "../theme/palette";
import { STROKE_MIN_ZOOM } from "../tiles/path-strokes";
import { WALK_BAND_OPACITY } from "../walks/strokes";
import { streetWidth } from "./street-score";
import { glZoom } from "./zoom";

// Lines along the routing graph, cut on the main thread: tree cover, sheds and walks.

/** The tree cover lines' source and layer id. */
export const TREE_COVER_SOURCE = "tree-cover";

/** The walk lines' source: every band in one source, tagged with its band. */
export const WALKS_SOURCE = "walks";

/** The sheds' GeoJSON source and line layer id. */
export const SHEDS_SOURCE = "sheds";

/** The round ends of shed lines that stop on a node. */
export const SHED_ENDS_LAYER = "sheds-ends";

/** The source layer device-made stroke tiles write their lines into. */
export const STROKES_SOURCE_LAYER = "strokes";

/** The one tile level tree cover and walk lines are cut and encoded at; they show from a level deeper. */
export const STROKES_LEVEL = 12;

/** Where an overlay's image hands over to its lines, which are full from `STROKE_MIN_ZOOM`. */
export const STROKE_HANDOFF_ZOOM = STROKE_MIN_ZOOM - 0.5;

const SHEDS_MIN_ZOOM = 11;
const MAX_ZOOM = 20;
// Past the map's deepest zoom: a layer with it as its maxzoom shows all the way in.
const PAST_EVERY_ZOOM = 24;
// The street-score curve's own base, so stops on it interpolate exactly.
const WIDTH_PER_ZOOM = 1.32;

/** A path line's width in px: the sidewalk curve from z14 in, one width on the ground further out. */
export function strokeWidth(tileZoom: number): number {
  return tileZoom >= STROKE_MIN_ZOOM
    ? streetWidth(tileZoom)
    : streetWidth(STROKE_MIN_ZOOM) / 2 ** (STROKE_MIN_ZOOM - tileZoom);
}

/** The widest a line shown from `fromZoom` reaches on the ground, in px at tile `level`. */
export function strokeReach(level: number, fromZoom: number): number {
  return strokeWidth(fromZoom) * 2 ** (level - fromZoom);
}

function widthExpression(fromZoom: number, scale = 1): ExpressionSpecification {
  const stops: number[] = [];
  for (let zoom = Math.floor(fromZoom); zoom <= MAX_ZOOM; zoom++) {
    stops.push(glZoom(zoom), strokeWidth(zoom) * scale);
  }
  return [
    "interpolate",
    ["exponential", WIDTH_PER_ZOOM],
    ["zoom"],
    ...stops,
  ] as ExpressionSpecification;
}

/** The lines' layer opacity: none before the handoff, `full` from its end. */
export function linesIn(full: number): ExpressionSpecification {
  return [
    "interpolate",
    ["linear"],
    ["zoom"],
    glZoom(STROKE_HANDOFF_ZOOM),
    0,
    glZoom(STROKE_MIN_ZOOM),
    full,
  ];
}

/** The image's opacity: `full` up to the handoff, none from its end. */
export function imageOut(full: number): ExpressionSpecification {
  return [
    "interpolate",
    ["linear"],
    ["zoom"],
    glZoom(STROKE_HANDOFF_ZOOM),
    full,
    glZoom(STROKE_MIN_ZOOM),
    0,
  ];
}

/**
 * Set an overlay's image pyramid at `opacity`: at every zoom while its lines are not yet drawn, since the
 * worker magnifies it to stand in, and handing over to them across the handoff once they are.
 */
export function standInImage(
  map: MapLibreMap,
  layerId: string,
  opacity: number,
  linesDrawn: boolean,
): void {
  map.setLayerZoomRange(
    layerId,
    0,
    linesDrawn ? glZoom(STROKE_MIN_ZOOM) : PAST_EVERY_ZOOM,
  );
  map.setPaintProperty(
    layerId,
    "raster-opacity",
    linesDrawn ? imageOut(opacity) : opacity,
  );
}

// Solid lines in a translucent layer, so pieces that meet or cross composite once rather than darken.
function strokeLayer(
  id: string,
  source: string,
  color: string,
  opacity: ExpressionSpecification,
): LineLayerSpecification {
  return {
    id,
    type: "line",
    source,
    "source-layer": STROKES_SOURCE_LAYER,
    minzoom: glZoom(STROKE_HANDOFF_ZOOM),
    layout: { visibility: "none", "line-cap": "butt", "line-join": "round" },
    paint: {
      "line-color": color,
      "line-width": widthExpression(STROKE_HANDOFF_ZOOM),
      "line-layer-opacity": opacity,
    },
  };
}

/** The tree cover lines, faded by the date with `setPaintProperty(…, "line-layer-opacity", linesIn(fade))`. */
export function treeCoverLayer(theme: ThemeName): LayerSpecification {
  return strokeLayer(
    TREE_COVER_SOURCE,
    TREE_COVER_SOURCE,
    TREE_COVER_COLOR[theme],
    linesIn(1),
  );
}

/** The walk lines' layer ids, one per band, weakest first. */
export const WALK_LAYERS: readonly string[] = WALK_BAND_OPACITY.map(
  (_, band) => `${WALKS_SOURCE}-${band}`,
);

/** The walk lines, one layer per band at its own opacity, so a stronger street reads as the indigo laid on thicker. */
export function walkLayers(theme: ThemeName): LayerSpecification[] {
  return WALK_BAND_OPACITY.map((opacity, band) => ({
    ...strokeLayer(
      WALK_LAYERS[band],
      WALKS_SOURCE,
      WALK_COLOR[theme],
      linesIn(opacity),
    ),
    filter: ["==", ["get", "band"], band],
  }));
}

/** The shed lines and their round ends, opaque, since a deck keeps all the rain off. */
export function shedLayers(theme: ThemeName): LayerSpecification[] {
  const color = SHED_COLOR[theme];
  return [
    {
      id: SHEDS_SOURCE,
      type: "line",
      source: SHEDS_SOURCE,
      minzoom: glZoom(SHEDS_MIN_ZOOM),
      filter: ["==", ["geometry-type"], "LineString"],
      layout: { visibility: "none", "line-cap": "butt", "line-join": "round" },
      paint: {
        "line-color": color,
        "line-width": widthExpression(SHEDS_MIN_ZOOM),
        "line-opacity": SHED_OPACITY,
      },
    },
    {
      id: SHED_ENDS_LAYER,
      type: "circle",
      source: SHEDS_SOURCE,
      minzoom: glZoom(SHEDS_MIN_ZOOM),
      filter: ["==", ["geometry-type"], "Point"],
      layout: { visibility: "none" },
      paint: {
        "circle-color": color,
        "circle-radius": widthExpression(SHEDS_MIN_ZOOM, 0.5),
        "circle-opacity": SHED_OPACITY,
      },
    },
  ];
}
