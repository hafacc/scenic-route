import type { ExpressionSpecification, LayerSpecification } from "maplibre-gl";
import {
  PALETTES,
  ROAD_OPACITY,
  rampCss,
  type ThemeName,
} from "../theme/palette";
import { glZoom } from "./zoom";

// Every sidewalk in the canopy ramp, shown with the canopy, offset from its street's centerline.

/** The street score's source and layer id. */
export const STREET_SCORE_SOURCE = "street-score";

/** The source layer the tile worker writes the sidewalks into. */
export const STREET_SCORE_SOURCE_LAYER = "streets";

/** The one tile level the sidewalks are encoded at: the street chunks' own. */
export const STREET_SCORE_LEVEL = 12;

/** How many bits of a density byte the color drops: a byte's level is `byte >> LEVEL_BITS`. */
export const LEVEL_BITS = 3;

/** The density levels drawn; 32 is finer than a 2 px line's alpha resolves. */
export const STREET_LEVELS = 256 >> LEVEL_BITS;

const MIN_ZOOM = 13; // below it the lines are hairlines
const MAX_ZOOM = 20;
// Lines read as street width: ~1.5 px at z13, 5 px at z17.
const BASE_WIDTH = 1.5;
const WIDTH_PER_ZOOM = 1.32;

/** A sidewalk line's width in px at a tile zoom. */
export function streetWidth(tileZoom: number): number {
  return BASE_WIDTH * WIDTH_PER_ZOOM ** (tileZoom - MIN_ZOOM);
}

/** The color of a density level: the canopy ramp at the level's middle, at the theme's road opacity. */
function levelColor(theme: ThemeName, level: number): string {
  return rampCss(
    PALETTES[theme].canopy,
    ((level << LEVEL_BITS) + (1 << (LEVEL_BITS - 1))) / 255,
    ROAD_OPACITY[theme],
  );
}

// Sidewalks ~14 m apart are one pixel at z13, so the offset is floored at a line width.
function offsetExpression(): ExpressionSpecification {
  const stops: unknown[] = [];
  for (let zoom = MIN_ZOOM; zoom <= MAX_ZOOM; zoom++) {
    stops.push(glZoom(zoom), [
      "*",
      ["get", "side"],
      ["max", streetWidth(zoom), ["*", ["get", "offset-z0"], 2 ** zoom]],
    ]);
  }
  return [
    "interpolate",
    ["exponential", 2],
    ["zoom"],
    ...stops,
  ] as ExpressionSpecification;
}

/** The sidewalk line layer, hidden until the canopy overlay turns it on. */
export function streetScoreLayer(theme: ThemeName): LayerSpecification {
  const colors: unknown[] = [levelColor(theme, 0)];
  for (let level = 1; level < STREET_LEVELS; level++) {
    colors.push(level, levelColor(theme, level));
  }
  return {
    id: STREET_SCORE_SOURCE,
    type: "line",
    source: STREET_SCORE_SOURCE,
    "source-layer": STREET_SCORE_SOURCE_LAYER,
    minzoom: glZoom(MIN_ZOOM),
    layout: {
      visibility: "none",
      // Runs meet butt to butt, since overlapping translucent lines bead.
      "line-cap": "butt",
      "line-join": "round",
    },
    paint: {
      "line-color": [
        "step",
        ["get", "level"],
        ...colors,
      ] as unknown as ExpressionSpecification,
      "line-width": [
        "interpolate",
        ["exponential", WIDTH_PER_ZOOM],
        ["zoom"],
        glZoom(MIN_ZOOM),
        streetWidth(MIN_ZOOM),
        glZoom(MAX_ZOOM),
        streetWidth(MAX_ZOOM),
      ],
      "line-offset": offsetExpression(),
    },
  };
}
