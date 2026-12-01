import { HEAT_TILE_SIZE, heatAlpha } from "../walks/heat-raster";
import type { Patch } from "./magnify";
import type { WalksParams } from "./protocol";
import type { TileRenderer } from "./renderer";
import { drawRamped } from "./theme-gl";
import { rampFor } from "./tree-cover";

// Your walks, drawn from the lines the page hands over; nothing about them is fetched or stored.

let lines = new Float64Array(0);

/** The streets the next tiles draw, as `heatLines` cuts them. */
export function setWalkLines(next: Float64Array<ArrayBuffer>): void {
  lines = next;
}

/** Draws one tile of the walks' glow. */
export const walksRenderer: TileRenderer<WalksParams, Patch | null> = {
  async load(_params, { z, x, y }) {
    const size = HEAT_TILE_SIZE;
    const alpha = heatAlpha(lines, z, x, y);
    if (alpha.every((value) => value === 0)) {
      return null;
    }
    const pixels = new Uint8ClampedArray(size * size * 4).fill(255);
    for (let pixel = 0; pixel < alpha.length; pixel++) {
      pixels[pixel * 4 + 3] = alpha[pixel];
    }
    const patch = new OffscreenCanvas(size, size);
    patch.getContext("2d")?.putImageData(new ImageData(pixels, size), 0, 0);
    return { patch, margin: 0, scale: 1 };
  },
  draw(context, patch, _coords, params, ratio) {
    drawRamped(context, patch, rampFor(params.color), ratio);
  },
};
