import { canopyRenderer } from "./canopy";
import { commercialRenderer } from "./commercial";
import { elevationRenderer } from "./elevation";
import { genusRenderer } from "./genus";
import { pollenRenderer } from "./pollen";
import type { DoneMessage, DrawMessage, ToWorker } from "./protocol";
import type { TileEncoder, TileRenderer } from "./renderer";
import { repeatable } from "./repaint";
import { shadeRenderer, warm as warmShade } from "./shade";
import { streetScoreEncoder } from "./street-score";
import { setShedDecks } from "./sweep";
import { setWorkerTheme } from "./theme";
import { type TileOutput, TileQueue } from "./tile-queue";
import { treeCoverRenderer } from "./tree-cover";
import { treeDotsEncoder } from "./tree-dots";
import { setWalkLines, walksRenderer } from "./walks";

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

async function encode<Params, Data>(
  encoder: TileEncoder<Params, Data>,
  params: Params,
  { coords }: DrawMessage,
  current: () => boolean,
): Promise<ArrayBuffer | null> {
  const data = await encoder.load(params, coords);
  if (!current()) {
    return null;
  }
  // The encoder's view is a window on a larger buffer; the copy is what gets transferred.
  return encoder.encode(data, coords, params).slice().buffer;
}

function rasterize(
  message: DrawMessage,
  current: () => boolean,
): Promise<TileOutput | null> {
  const { params } = message;
  switch (params.kind) {
    case "street-score":
      return encode(streetScoreEncoder, params, message, current);
    case "commercial":
      return run(commercialRenderer, params, message, current);
    case "tree-dots":
      return encode(treeDotsEncoder, params, message, current);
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
    case "tree-cover":
      return run(treeCoverRenderer, params, message, current);
    case "walks":
      return run(walksRenderer, params, message, current);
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
  } else if (message.type === "walk-lines") {
    setWalkLines(message.lines);
  } else if (message.type === "theme") {
    setWorkerTheme(message.theme);
  } else if (message.type === "cancel") {
    queue.cancel(message.tileKey);
  } else {
    queue.draw(message);
  }
};
