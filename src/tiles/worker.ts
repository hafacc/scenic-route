import { canopyRenderer } from "./canopy";
import { commercialRenderer } from "./commercial";
import { elevationRenderer } from "./elevation";
import { genusRenderer } from "./genus";
import { historicRenderer } from "./historic";
import { industrialRenderer } from "./industrial";
import { linesRenderer } from "./lines";
import { poiRenderer } from "./poi";
import { pollenRenderer } from "./pollen";
import type { DoneMessage, DrawMessage, ToWorker } from "./protocol";
import type { TileRenderer } from "./renderer";
import { repeatable } from "./repaint";
import { shadeRenderer, warm as warmShade } from "./shade";
import { streetScoreRenderer } from "./street-score";
import { strokesRenderer } from "./strokes";
import { subwayRenderer } from "./subway";
import { setShedDecks } from "./sweep";
import { setWorkerTheme } from "./theme";
import { TileQueue } from "./tile-queue";
import { treeCoverRenderer } from "./tree-cover";
import { treeDotsRenderer } from "./tree-dots";

// `self` types as a Window under the app's dom lib, and the webworker lib conflicts with it.
const scope = globalThis as unknown as {
  onmessage: ((event: MessageEvent<ToWorker>) => void) | null;
  postMessage(message: DoneMessage, transfer: Transferable[]): void;
};

const TILE_SIZE = 256;

// One canvas for every tile: each draw ends by handing its pixels off as a bitmap.
let scratch: OffscreenCanvas | null = null;

function canvasFor(ratio: number): OffscreenCanvas {
  const size = TILE_SIZE * ratio;
  if (!scratch || scratch.width !== size) {
    scratch = new OffscreenCanvas(size, size);
  }
  return scratch;
}

async function run<Params, Data>(
  renderer: TileRenderer<Params, Data>,
  params: Params,
  { coords, ratio }: DrawMessage,
  current: () => boolean,
): Promise<ImageBitmap | null> {
  const data = await renderer.load(params, coords);
  if (!current()) {
    return null;
  }
  const canvas = canvasFor(ratio);
  const context = canvas.getContext("2d");
  if (!context) {
    throw new Error("no 2d context for the tile canvas");
  }
  repeatable(context, ratio, (target) => {
    renderer.draw(target, data, coords, params, ratio);
  })();
  return canvas.transferToImageBitmap();
}

function rasterize(
  message: DrawMessage,
  current: () => boolean,
): Promise<ImageBitmap | null> {
  const { params } = message;
  switch (params.kind) {
    case "street-score":
      return run(streetScoreRenderer, params, message, current);
    case "commercial":
      return run(commercialRenderer, params, message, current);
    case "lines":
      return run(linesRenderer, params, message, current);
    case "industrial":
      return run(industrialRenderer, params, message, current);
    case "historic":
      return run(historicRenderer, params, message, current);
    case "subway":
      return run(subwayRenderer, params, message, current);
    case "poi":
      return run(poiRenderer, params, message, current);
    case "tree-dots":
      return run(treeDotsRenderer, params, message, current);
    case "canopy":
      return run(canopyRenderer, params, message, current);
    case "genus":
      return run(genusRenderer, params, message, current);
    case "pollen":
      return run(pollenRenderer, params, message, current);
    case "elevation":
      return run(elevationRenderer, params, message, current);
    case "shade":
      return run(shadeRenderer, params, message, current);
    case "strokes":
      return run(strokesRenderer, params, message, current);
    case "tree-cover":
      return run(treeCoverRenderer, params, message, current);
  }
}

const queue = new TileQueue(rasterize, (done, transfer) => {
  scope.postMessage(done, transfer);
});

scope.onmessage = ({ data: message }) => {
  if (message.type === "shade-prefetch") {
    warmShade(message);
  } else if (message.type === "shed-decks") {
    setShedDecks(message.decks);
  } else if (message.type === "theme") {
    setWorkerTheme(message.theme);
  } else if (message.type === "cancel") {
    queue.cancel(message.tileKey);
  } else {
    queue.draw(message);
  }
};
