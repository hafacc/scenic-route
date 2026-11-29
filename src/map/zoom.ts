import type { ExpressionSpecification } from "maplibre-gl";

// Tile zoom is the app's own number (256 px tiles: `at=`, every constant); GL zoom is MapLibre's (512 px).

/** Web Mercator ground resolution of a 256 px tile at z0 on the equator. */
export const EQUATOR_METERS_PER_PX = 156_543.033_92;

/** MapLibre's zoom for a tile zoom. */
export function glZoom(tileZoom: number): number {
  return tileZoom - 1;
}

/** The tile zoom for MapLibre's zoom. */
export function tileZoom(glZoom: number): number {
  return glZoom + 1;
}

/**
 * A width in meters as px: base-2 between whole tile zooms, floored at `floorPx` at each one.
 *
 * `widthAtZ0` is the feature's px at tile zoom 0, so the px at tile zoom z is it times 2^z.
 */
export function groundWidth(
  widthAtZ0: ExpressionSpecification,
  floorPx: number,
  fromZoom: number,
  toZoom: number,
): ExpressionSpecification {
  const stops: unknown[] = [];
  for (let zoom = fromZoom; zoom <= toZoom; zoom++) {
    stops.push(glZoom(zoom), ["max", floorPx, ["*", widthAtZ0, 2 ** zoom]]);
  }
  return [
    "interpolate",
    ["exponential", 2],
    ["zoom"],
    ...stops,
  ] as ExpressionSpecification;
}

/** A length in meters as px at tile zoom 0 at `latitude`: the unit `groundWidth` scales. */
export function pxAtZ0(meters: number, latitude: number): number {
  return (
    meters / (EQUATOR_METERS_PER_PX * Math.cos((latitude * Math.PI) / 180))
  );
}
