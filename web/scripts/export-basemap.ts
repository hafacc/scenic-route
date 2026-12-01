// Writes shared/basemap/: the map style the native apps load for each theme, and the label glyphs
// it names, so the apps draw the same map as the web and label it offline.

import { copyFile, mkdir, readdir, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import type {
  LayerSpecification,
  SourceSpecification,
  StyleSpecification,
} from "maplibre-gl";
import { basemapUrl, PUBLISHED_KEY } from "../src/basemap/layer";
import { BASEMAP_SOURCE } from "../src/basemap/rules";
import { mapStyle } from "../src/map/style";
import type { ThemeName } from "../src/theme/palette";
import { SHARED_DIR, stableJson } from "./shared-json";

/** Where the exported style and glyphs go. */
export const BASEMAP_DIR = join(SHARED_DIR, "basemap");

/**
 * The host the apps answer themselves: overlay tiles drawn by the core and the bundled glyphs.
 *
 * Under the reserved `.invalid` domain, so a request the app fails to catch never reaches a server.
 */
export const LOCAL_HOST = "https://local.scenic.invalid";

/**
 * The overlay sources the apps leave out: those of the overlays no lens shows (canopy with its
 * street score, elevation, shade, highways and industrial lots), as the apps show lenses only.
 */
export const LEFT_OUT_SOURCES: readonly string[] = [
  "canopy",
  "street-score",
  "elevation",
  "shade-a",
  "shade-b",
  "highways",
  "industrial",
];

/**
 * Where the apps answer a GeoJSON source's features at runtime: the style ships each GeoJSON source
 * as an empty FeatureCollection, and the app points it here once it knows the region.
 */
export const GEOJSON_TEMPLATE = `${LOCAL_HOST}/geojson/{region}/{source}.json`;

const FONTS_DIR = join(import.meta.dirname, "../static/fonts");

function sourceOf(layer: LayerSpecification): string | null {
  return "source" in layer && typeof layer.source === "string"
    ? layer.source
    : null;
}

/**
 * The layer's paint for MapLibre Native, which has no `*-layer-opacity` and drops a layer naming
 * one: each folds into the per-feature `*-opacity`. Where pieces of one layer overlap they then
 * darken each other, rather than compositing once as the web's layer opacity does.
 */
export function nativePaint(
  paint: Record<string, unknown>,
): Record<string, unknown> {
  const folded: Record<string, unknown> = {};
  for (const [property, value] of Object.entries(paint)) {
    if (!property.endsWith("-layer-opacity")) {
      folded[property] = value;
    }
  }
  for (const [property, value] of Object.entries(paint)) {
    if (property.endsWith("-layer-opacity")) {
      const own = property.replace(/-layer-opacity$/, "-opacity");
      const kept = folded[own];
      if (kept === undefined) {
        folded[own] = value;
      } else if (typeof kept === "number" && typeof value === "number") {
        folded[own] = kept * value;
      } else {
        throw new Error(`can't fold ${property} into an expression ${own}`);
      }
    }
  }
  return folded;
}

/** Points each `scenic://` tile template at the apps' local host, with the theme in the path. */
function localTiles(
  source: SourceSpecification,
  theme: ThemeName,
): SourceSpecification {
  if (!("tiles" in source) || source.tiles === undefined) {
    return source;
  }
  // The theme rides in the path so neither MapLibre nor its cache serves one theme's tiles to the other.
  return {
    ...source,
    tiles: source.tiles.map((template) =>
      template.replace(/^scenic:\/\//, `${LOCAL_HOST}/${theme}/`),
    ),
  };
}

/**
 * The web's style for one theme, pointed at the apps' local host: every overlay source and layer
 * but `LEFT_OUT_SOURCES`.
 *
 * Raster and vector overlay tiles come from `<LOCAL_HOST>/<theme>/<source>/{z}/{x}/{y}`, which the
 * core draws. GeoJSON sources stay empty FeatureCollections, keeping the web's options (such as
 * `tolerance`), for the app to point at `GEOJSON_TEMPLATE`. Layers start hidden, as on the web,
 * with their paint made readable by MapLibre Native (`nativePaint`).
 */
export function nativeStyle(theme: ThemeName): StyleSpecification {
  const style = mapStyle(theme);
  const left = new Set(LEFT_OUT_SOURCES);
  const sources: Record<string, SourceSpecification> = {};
  for (const [id, source] of Object.entries(style.sources)) {
    if (id === BASEMAP_SOURCE) {
      // Never a local key from .env.local: the apps send the site's origin, which the published key allows.
      sources[id] = {
        ...source,
        tiles: [basemapUrl(PUBLISHED_KEY)],
      } as SourceSpecification;
    } else if (!left.has(id)) {
      sources[id] = localTiles(source, theme);
    }
  }
  return {
    ...style,
    glyphs: `${LOCAL_HOST}/fonts/{fontstack}/{range}.pbf`,
    sources,
    layers: style.layers
      .filter((layer) => {
        const source = sourceOf(layer);
        return source === null || !left.has(source);
      })
      .map((layer) =>
        "paint" in layer && layer.paint !== undefined
          ? ({
              ...layer,
              paint: nativePaint(layer.paint as Record<string, unknown>),
            } as LayerSpecification)
          : layer,
      ),
  };
}

/** Writes both themes' styles and copies the glyph ranges the web ships; returns the paths written. */
export async function exportBasemap(): Promise<string[]> {
  await mkdir(BASEMAP_DIR, { recursive: true });
  const written: string[] = [];
  for (const theme of ["light", "dark"] as const) {
    const path = join(BASEMAP_DIR, `${theme}.json`);
    await writeFile(path, stableJson(nativeStyle(theme)));
    written.push(path);
  }
  const fonts = join(BASEMAP_DIR, "fonts");
  await rm(fonts, { recursive: true, force: true });
  for (const stack of await readdir(FONTS_DIR)) {
    await mkdir(join(fonts, stack), { recursive: true });
    for (const range of await readdir(join(FONTS_DIR, stack))) {
      await copyFile(join(FONTS_DIR, stack, range), join(fonts, stack, range));
    }
  }
  written.push(fonts);
  return written;
}
