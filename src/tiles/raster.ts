// Tile pixels are what gets the tab killed on iOS; capping ratio 3 at 2 saves 56% of bytes.
const MAX_RATIO = 2;

/** The device pixel ratio, capped, for the map's canvas and every overlay tile. */
export function tileRatio(): number {
  return Math.min(window.devicePixelRatio || 1, MAX_RATIO);
}
