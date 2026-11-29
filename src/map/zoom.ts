// Tile zoom is the app's own number (256 px tiles: `at=`, every constant); GL zoom is MapLibre's (512 px).

/** MapLibre's zoom for a tile zoom. */
export function glZoom(tileZoom: number): number {
  return tileZoom - 1;
}

/** The tile zoom for MapLibre's zoom. */
export function tileZoom(glZoom: number): number {
  return glZoom + 1;
}
