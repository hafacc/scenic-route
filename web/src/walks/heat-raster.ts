// Pure, so the tile worker can draw a tile without the routing graph or the page.

export const HEAT_TILE_SIZE = 256;

// About a block's width at z13 and further out.
const HEAT_RADIUS_PX = 3;
const HEAT_RADIUS_ZOOM = 13;
// Closer in the glow narrows toward the sidewalk it follows: 20 m across at z16, 7 m at z19.
const HEAT_RADIUS_PER_ZOOM = 1.4;
// One street walked today lands at five sixths.
const HEAT_GAIN = 1.8;

/** How far from a street its glow reaches, in px of a tile at `z`. */
export function heatRadius(z: number): number {
  return (
    HEAT_RADIUS_PX *
    HEAT_RADIUS_PER_ZOOM ** Math.max(0, Math.trunc(z) - HEAT_RADIUS_ZOOM)
  );
}

// The integral from 0 to `along` of a cone of `radius`, on a line `away` from its center.
function coneTo(along: number, away: number, radius: number): number {
  const slant = Math.sqrt(away * away + along * along);
  const flat = Math.abs(along);
  const curved = away * away * Math.log((flat + slant) / away);
  const area = flat - (flat * slant + curved) / (2 * radius);
  return along < 0 ? -area : area;
}

/**
 * One alpha byte per pixel: each line's integral under a cone around the pixel, summed, so lines
 * meeting end to end read as one; a sum past what the strongest of them gives alone is cut to it,
 * so a corner or a crossing is no darker than its streets.
 */
export function heatAlpha(
  lines: Float64Array,
  z: number,
  x: number,
  y: number,
): Uint8ClampedArray {
  const size = HEAT_TILE_SIZE;
  const scale = 2 ** z;
  const sums = new Float32Array(size * size);
  const tops = new Float32Array(size * size);
  const radius = heatRadius(z);
  for (let at = 0; at + 4 < lines.length; at += 5) {
    const x0 = lines[at] * scale - x * size;
    const y0 = lines[at + 1] * scale - y * size;
    const x1 = lines[at + 2] * scale - x * size;
    const y1 = lines[at + 3] * scale - y * size;
    const familiarity = lines[at + 4];
    const length = Math.sqrt((x1 - x0) * (x1 - x0) + (y1 - y0) * (y1 - y0));
    const fromX = Math.max(0, Math.floor(Math.min(x0, x1) - radius));
    const toX = Math.min(size - 1, Math.ceil(Math.max(x0, x1) + radius));
    const fromY = Math.max(0, Math.floor(Math.min(y0, y1) - radius));
    const toY = Math.min(size - 1, Math.ceil(Math.max(y0, y1) + radius));
    if (length === 0 || fromX > toX || fromY > toY) {
      continue;
    }
    const unitX = (x1 - x0) / length;
    const unitY = (y1 - y0) / length;
    for (let row = fromY; row <= toY; row++) {
      for (let column = fromX; column <= toX; column++) {
        const right = column + 0.5 - x0;
        const down = row + 0.5 - y0;
        // Never quite on the line, where the integral's logarithm has no value.
        const away = Math.max(1e-6, Math.abs(right * unitY - down * unitX));
        if (away >= radius) {
          continue;
        }
        const along = right * unitX + down * unitY;
        const reach = Math.sqrt(radius * radius - away * away);
        const from = Math.max(-along, -reach);
        const to = Math.min(length - along, reach);
        if (from < to) {
          const pixel = row * size + column;
          sums[pixel] +=
            familiarity *
            (coneTo(to, away, radius) - coneTo(from, away, radius));
          tops[pixel] = Math.max(tops[pixel], familiarity);
        }
      }
    }
  }
  const alpha = new Uint8ClampedArray(size * size);
  for (let pixel = 0; pixel < alpha.length; pixel++) {
    const share = Math.min(sums[pixel] / radius, tops[pixel]);
    alpha[pixel] = Math.round(255 * (1 - Math.exp(-HEAT_GAIN * share)));
  }
  return alpha;
}
