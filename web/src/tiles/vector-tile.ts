import { fromGeojsonVt } from "@maplibre/vt-pbf";
import { projectX, projectY } from "./mercator";
import type { TileCoords } from "./protocol";

// Vector tiles made on the device, answered through `scenic://` from the tile worker or the page.

/** Units across one device-made tile: a level-12 tile redrawn at tile zoom 20 keeps a pixel of precision. */
export const VECTOR_EXTENT = 65_536;

const TILE_PIXELS = 256;

/** A feature's properties, which style expressions read with `["get", name]`. */
export type TileTags = Record<string, number | string | boolean>;

/** One point or line in tile units (0 to VECTOR_EXTENT across the tile, y running south). */
export type TileFeature =
  | { type: "point"; point: [number, number]; tags: TileTags }
  | { type: "line"; line: [number, number][]; tags: TileTags };

// The shape `fromGeojsonVt` reads: type 1 is a point list, type 2 a list of lines.
interface EncodedFeature {
  type: 1 | 2;
  geometry: [number, number][] | [number, number][][];
  tags: TileTags;
}

/** Encode features, keyed by source-layer name, as one vector tile. */
export function encodeVectorTile(
  layers: Record<string, readonly TileFeature[]>,
): Uint8Array {
  const encoded: Record<string, { features: EncodedFeature[] }> = {};
  for (const [name, features] of Object.entries(layers)) {
    encoded[name] = {
      features: features.map((feature) =>
        feature.type === "point"
          ? { type: 1, geometry: [feature.point], tags: feature.tags }
          : { type: 2, geometry: [feature.line], tags: feature.tags },
      ),
    };
  }
  return fromGeojsonVt(encoded as never, {
    version: 2,
    extent: VECTOR_EXTENT,
  });
}

/** Where a longitude and latitude fall in a tile's units, rounded as the encoding stores them. */
export function tileUnits(
  coords: TileCoords,
  lng: number,
  lat: number,
): [number, number] {
  const scale = VECTOR_EXTENT / TILE_PIXELS;
  return [
    Math.round((projectX(lng, coords.z) - coords.x * TILE_PIXELS) * scale),
    Math.round((projectY(lat, coords.z) - coords.y * TILE_PIXELS) * scale),
  ];
}
