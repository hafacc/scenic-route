// Bundled for the browser by scripts/golden-washes.ts: draws one wash tile with the web's own tile
// worker code, as src/tiles/worker.ts does, and hands back the PNG.

import { setDataBase } from "../src/data/url";
import type { ThemeName } from "../src/theme/palette";
import { canopyRenderer } from "../src/tiles/canopy";
import { commercialRenderer } from "../src/tiles/commercial";
import { elevationRenderer } from "../src/tiles/elevation";
import { genusRenderer } from "../src/tiles/genus";
import { pollenRenderer } from "../src/tiles/pollen";
import type { TileCoords } from "../src/tiles/protocol";
import type { TileRenderer } from "../src/tiles/renderer";
import { repeatable } from "../src/tiles/repaint";
import { shadeRenderer } from "../src/tiles/shade";
import { setWorkerTheme } from "../src/tiles/theme";
import { treeCoverRenderer } from "../src/tiles/tree-cover";
import type { WashParams } from "./golden-washes";

const TILE_SIZE = 256;

/**
 * Per wash name, state the worker gets by message rather than in a tile's params (the shed decks,
 * say), set before each draw; the theme is always set.
 */
const PREPARE: Partial<Record<string, () => void | Promise<void>>> = {};

async function draw<Params, Data>(
  renderer: TileRenderer<Params, Data>,
  params: Params,
  coords: TileCoords,
  ratio: number,
): Promise<number[] | null> {
  const data = await renderer.load(params, coords);
  if (data === null) {
    return null;
  }
  const canvas = new OffscreenCanvas(TILE_SIZE * ratio, TILE_SIZE * ratio);
  const context = canvas.getContext("2d");
  if (!context) {
    throw new Error("no 2d context");
  }
  repeatable(context, ratio, (target) => {
    renderer.draw(target, data, coords, params, ratio);
  })();
  const blob = await canvas.convertToBlob({ type: "image/png" });
  return [...new Uint8Array(await blob.arrayBuffer())];
}

/** Draws one tile and returns its PNG, or null where the renderer has nothing to draw. */
async function renderWash(
  wash: string,
  params: WashParams,
  coords: TileCoords,
  theme: ThemeName,
  ratio: number,
): Promise<number[] | null> {
  setDataBase(`${location.origin}/`);
  setWorkerTheme(theme);
  await PREPARE[wash]?.();
  switch (params.kind) {
    case "canopy":
      return draw(canopyRenderer, params, coords, ratio);
    case "commercial":
      return draw(commercialRenderer, params, coords, ratio);
    case "genus":
      return draw(genusRenderer, params, coords, ratio);
    case "pollen":
      return draw(pollenRenderer, params, coords, ratio);
    case "elevation":
      return draw(elevationRenderer, params, coords, ratio);
    case "shade":
      return draw(shadeRenderer, params, coords, ratio);
    case "tree-cover":
      return draw(treeCoverRenderer, params, coords, ratio);
  }
}

(globalThis as unknown as { renderWash: typeof renderWash }).renderWash =
  renderWash;
