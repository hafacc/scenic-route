import { awaitFeedMap, fetchFeed } from "../data/feeds";
import { fetchData } from "../data/url";
import { type ReadFile, type ReadTile, useCore } from "./core";
import { createDispatch } from "./dispatch";
import type { RouterRequest, RouterResponse } from "./protocol";
import * as wasm from "./wasm/scenic_wasm";

// Declared here because the webworker lib redefines DOM types the rest of the app is checked against.
interface RouterScope {
  postMessage(response: RouterResponse): void;
  onmessage: ((event: MessageEvent<RouterRequest>) => void) | null;
}

const TILE_SIZE = 256;

const read: ReadFile = async (path, kind) => {
  const response = await (kind === "feed" ? fetchFeed(path) : fetchData(path));
  if (response.status === 404) {
    return null;
  } else if (!response.ok) {
    throw new Error(`${path}: ${response.status} ${response.statusText}`);
  }
  return new Uint8Array(await response.arrayBuffer());
};

// Decoded by the browser, unpremultiplied, as the map's shader reads the same tiles.
const readTile: ReadTile = async (layer, tileX, tileY) => {
  const path = `tiles/pollen-field/${layer}/14/${tileX}/${tileY}.webp`;
  const response = await fetchData(path);
  if (response.status === 404) {
    return null;
  } else if (!response.ok) {
    throw new Error(`${path}: ${response.status}`);
  }
  const bitmap = await createImageBitmap(await response.blob(), {
    premultiplyAlpha: "none",
    colorSpaceConversion: "none",
  });
  const canvas = new OffscreenCanvas(TILE_SIZE, TILE_SIZE);
  const context = canvas.getContext("2d");
  if (context === null) {
    throw new Error("no 2d context for a pollen tile");
  }
  context.drawImage(bitmap, 0, 0);
  bitmap.close();
  const { data } = context.getImageData(0, 0, TILE_SIZE, TILE_SIZE);
  return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
};

const scope = self as unknown as RouterScope;
awaitFeedMap();
const dispatch = createDispatch(
  { started: wasm.default().then(() => useCore(wasm)), read, readTile },
  (response) => scope.postMessage(response),
);

scope.onmessage = (event: MessageEvent<RouterRequest>): void => {
  void dispatch.receive(event.data);
};
