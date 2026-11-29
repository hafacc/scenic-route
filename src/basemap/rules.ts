import { layers } from "@protomaps/basemaps";
import type { LayerSpecification } from "maplibre-gl";
import type { Flavor } from "./flavor";

// Adjustments on top of Protomaps' own layers so a library upgrade keeps its improvements.
// Voyager's street ribbons are visibly fatter than Protomaps'.
const ROAD_WIDTH = 1.45;

// The old Leaflet map evaluated these widths at its 256 px tile zoom, one above MapLibre's.
const WIDTH_ZOOM_SHIFT = 1;

// Voyager names about twice as many streets at z15; streets with no name in the tile still can't be.
const LABEL_ZOOM_SHIFT = 2;

// Today's map draws no icons, so no sprite is loaded: these only ever draw icons (shields, one-way
// arrows, POI markers), and a POI's name is not drawn without its marker either.
const ICON_LAYERS = new Set(["roads_shields", "roads_oneway", "pois"]);

// Today's map names no neighborhoods and no rivers along their course.
const UNNAMED_LAYERS = new Set(["places_subplace", "water_waterway_label"]);

// Today's map draws every street in the major road color with no casing, its width set by kind alone.
const STREET_LAYER =
  /^roads_(?:tunnels_|bridges_)?(other|minor|minor_service|link|major|highway)$/;

// Today's widths per kind where they differ from Protomaps' MapLibre ones, at today's tile zoom.
const STREET_WIDTHS = new Map<string, unknown[]>([
  ["other", ["interpolate", ["exponential", 1.6], ["zoom"], 14, 0, 20, 7]],
  ["minor", ["interpolate", ["exponential", 1.6], ["zoom"], 13, 0, 18, 8]],
  [
    "minor_service",
    ["interpolate", ["exponential", 1.6], ["zoom"], 13, 0, 18, 8],
  ],
]);

/** The source id the basemap layers read. */
export const BASEMAP_SOURCE = "protomaps";

type Expression = unknown[];

// An interpolation's stops alternate input zoom and output width.
function scaledWidth(width: unknown, factor: number): unknown {
  if (typeof width === "number") {
    return width * factor;
  } else if (Array.isArray(width) && width[0] === "interpolate") {
    const [operator, curve, input, ...stops] = width as Expression;
    return [
      operator,
      curve,
      input,
      ...stops.map((stop, index) => {
        if (typeof stop !== "number") {
          return stop;
        } else if (index % 2 === 1) {
          return stop * factor;
        } else {
          return stop - WIDTH_ZOOM_SHIFT;
        }
      }),
    ];
  } else {
    return width;
  }
}

function asStreet(
  layer: LayerSpecification,
  flavor: Flavor,
): LayerSpecification {
  const kind = STREET_LAYER.exec(layer.id)?.[1];
  if (kind !== undefined && layer.type === "line") {
    return {
      ...layer,
      paint: {
        ...layer.paint,
        "line-color": flavor.major as string,
        "line-width": (STREET_WIDTHS.get(kind) ??
          layer.paint?.["line-width"]) as never,
      },
    };
  } else {
    return layer;
  }
}

function adjusted(layer: LayerSpecification): LayerSpecification {
  const sourceLayer = "source-layer" in layer ? layer["source-layer"] : null;
  // Rail is a dash, which today's map never widened.
  if (
    layer.type === "line" &&
    sourceLayer === "roads" &&
    layer.id !== "roads_rail" &&
    layer.paint?.["line-width"] !== undefined
  ) {
    return {
      ...layer,
      paint: {
        ...layer.paint,
        "line-width": scaledWidth(
          layer.paint["line-width"],
          ROAD_WIDTH,
        ) as never,
      },
    };
  } else if (
    layer.type === "symbol" &&
    sourceLayer === "roads" &&
    layer.minzoom !== undefined
  ) {
    return { ...layer, minzoom: Math.max(0, layer.minzoom - LABEL_ZOOM_SHIFT) };
  } else if (layer.type === "symbol" && layer.layout?.["icon-image"]) {
    const { "icon-image": _icon, ...layout } = layer.layout;
    return { ...layer, layout };
  } else {
    return layer;
  }
}

/**
 * The basemap's layers for one flavor: Protomaps' own, streets drawn as today's map drew them (one
 * color, no casing, widened), street names earlier, iconless.
 *
 * Boundaries are dropped: in range only county lines draw, which in New York cut through the boroughs.
 */
export function basemapLayers(flavor: Flavor): LayerSpecification[] {
  return (
    layers(BASEMAP_SOURCE, flavor as never, {
      lang: "en",
    }) as LayerSpecification[]
  )
    .filter(
      (layer) =>
        !("source-layer" in layer && layer["source-layer"] === "boundaries") &&
        !ICON_LAYERS.has(layer.id) &&
        !UNNAMED_LAYERS.has(layer.id) &&
        !(
          "source-layer" in layer &&
          layer["source-layer"] === "roads" &&
          layer.id.includes("casing")
        ),
    )
    .map((layer) => adjusted(asStreet(layer, flavor)));
}
