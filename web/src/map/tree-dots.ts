import type {
  ExpressionSpecification,
  FilterSpecification,
  LayerSpecification,
} from "maplibre-gl";
import { GENUS_COUNT, genusCss, OTHER_GENUS_ID } from "../tree-cover/genus";
import { glZoom, groundWidth } from "./zoom";

// Every street tree as a disc at its crown's true size, over the genus wash, full from tile zoom 15.

/** The tree dots' source and layer id. */
export const TREE_DOTS_SOURCE = "tree-dots";

/** The source layer the tile worker writes the trees into. */
export const TREE_DOTS_SOURCE_LAYER = "trees";

/** The one tile level the trees are encoded at; MapLibre redraws it at every deeper zoom. */
export const TREE_DOTS_LEVEL = 13;

/** The tile zoom where the dots start to fade in over the wash: a level-13 source shows from 14. */
export const DOTS_ZOOM = 14.5;

/** How many tile zooms the wash-to-dots handoff takes. */
export const DOTS_FADE_ZOOMS = 0.5;

const MIN_DOT_PX = 1.5; // a visibility floor; above it the dot is the crown's true size
const MAX_DOT_ZOOM = 20;
// Under the wash's hue at full strength, so a dot sits in its palette rather than on top of it.
const DOT_ALPHA = 0.75;

/** The dots' color: each tree's genus, or `plain` for them all. */
export function dotsColor(
  plain: string | null,
): string | ExpressionSpecification {
  if (plain === null) {
    const colors: unknown[] = [];
    for (let id = 0; id < GENUS_COUNT; id++) {
      colors.push(id, genusCss(id));
    }
    return [
      "match",
      ["get", "genus"],
      ...colors,
      genusCss(OTHER_GENUS_ID),
    ] as unknown as ExpressionSpecification;
  } else {
    return plain;
  }
}

/** The circle layer drawing the trees, hidden until the genus overlay turns it on. */
export function treeDotsLayer(): LayerSpecification {
  return {
    id: TREE_DOTS_SOURCE,
    type: "circle",
    source: TREE_DOTS_SOURCE,
    "source-layer": TREE_DOTS_SOURCE_LAYER,
    minzoom: glZoom(DOTS_ZOOM),
    layout: { visibility: "none" },
    paint: {
      "circle-radius": groundWidth(
        ["get", "radius-z0"],
        MIN_DOT_PX,
        Math.floor(DOTS_ZOOM),
        MAX_DOT_ZOOM,
      ),
      "circle-color": dotsColor(null),
      "circle-opacity": [
        "interpolate",
        ["linear"],
        ["zoom"],
        glZoom(DOTS_ZOOM),
        0,
        glZoom(DOTS_ZOOM + DOTS_FADE_ZOOMS),
        DOT_ALPHA,
      ],
    },
  };
}

/** The dots' filter for the legend's selection: only the enabled genera draw. */
export function genusFilter(enabled: ReadonlySet<number>): FilterSpecification {
  return [
    "in",
    ["get", "genus"],
    ["literal", [...enabled].sort((left, right) => left - right)],
  ];
}
