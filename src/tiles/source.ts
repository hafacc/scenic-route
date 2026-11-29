import {
  addProtocol,
  type GetResourceResponse,
  type Map as MapLibreMap,
  type RasterTileSource,
  type RequestParameters,
} from "maplibre-gl";
import type { CityBounds } from "../cities";
import type { OverlayId } from "../overlays/registry";
import { watchSourceStatus } from "../overlays/status";
import { currentTheme, subscribeTheme } from "../theme/current";
import { projectX, projectY } from "./mercator";
import type {
  DoneMessage,
  ShadePrefetchMessage,
  TileCoords,
  TileParams,
  ToWorker,
} from "./protocol";
import { tileRatio } from "./raster";
import type { ShedDecks } from "./shed-decks";

// Every overlay tile reaches MapLibre through one `scenic://` protocol, answered by the tile worker.

/** The URL scheme MapLibre hands to this module's handler. */
const SCENIC_PROTOCOL = "scenic";

/** The glyph URL template for the map style; ranges we do not ship answer empty. */
export const GLYPHS_URL = `${SCENIC_PROTOCOL}://fonts/{fontstack}/{range}.pbf`;

// The Latin ranges of the stacks the basemap names, in static/fonts/.
const SHIPPED_FONTS = new Set([
  "Noto Sans Regular",
  "Noto Sans Medium",
  "Noto Sans Italic",
]);
const SHIPPED_RANGES = new Set(["0-255", "256-511", "8192-8447"]);

/** The tile URL template of an overlay source. */
export function tileTemplate(sourceId: string): string {
  return `${SCENIC_PROTOCOL}://${sourceId}/{z}/{x}/{y}`;
}

/** What the worker draws one tile from, and buffers handed over with it. */
export interface DrawRequest {
  params: TileParams;
  transfer?: Transferable[];
}

/** Decides what a tile draws; null answers an empty tile. */
export type TileRequest = (
  coords: TileCoords,
  signal: AbortSignal,
) => DrawRequest | null | Promise<DrawRequest | null>;

/** A request answering empty for a tile wholly outside `bounds`. */
export function withinBounds(
  bounds: CityBounds,
  request: TileRequest,
): TileRequest {
  return (coords, signal) => {
    const { x, y, z } = coords;
    const tilePixels = 256;
    const left = projectX(bounds.west, z) / tilePixels;
    const right = projectX(bounds.east, z) / tilePixels;
    const top = projectY(bounds.north, z) / tilePixels;
    const bottom = projectY(bounds.south, z) / tilePixels;
    const inside = x + 1 > left && x < right && y + 1 > top && y < bottom;
    return inside ? request(coords, signal) : null;
  };
}

interface Attached {
  map: MapLibreMap;
  request: TileRequest;
  // Tiles asked for and not yet answered, and the failures among them.
  inFlight: number;
  errors: number;
  // Tiles of the burst answered rather than aborted: a burst with none drew nothing to settle on.
  answered: number;
  report: ((reachable: boolean) => void) | null;
  onSettled: (() => void) | null;
}

const attached = new Map<string, Attached>();

interface PendingTile {
  resolve: (bitmap: ImageBitmap) => void;
  reject: (error: Error) => void;
}

// One worker: blobs are shared across overlays, and draws reuse scratch buffers one tile at a time.
let worker: Worker | undefined;
const pending = new Map<number, PendingTile>();
let nextTileKey = 0;

function tileWorker(): Worker {
  if (!worker) {
    const started = new Worker(new URL("./worker.ts", import.meta.url), {
      type: "module",
    });
    started.addEventListener(
      "message",
      ({ data }: MessageEvent<DoneMessage>) => {
        const entry = pending.get(data.tileKey);
        pending.delete(data.tileKey);
        if (!entry) {
          data.bitmap?.close();
        } else if (data.bitmap) {
          entry.resolve(data.bitmap);
        } else {
          entry.reject(new Error(data.error ?? "the tile worker drew nothing"));
        }
      },
    );
    // Before any draw, so the first tile isn't painted in the light default.
    const theme: ToWorker = { type: "theme", theme: currentTheme() };
    started.postMessage(theme);
    worker = started;
  }
  return worker;
}

/** Warm the worker's cache with the shade bins the clock is about to reach. */
export function prefetchShadeTiles(message: ShadePrefetchMessage): void {
  tileWorker().postMessage(message);
}

/** Hand the day's shed decks to the worker. Copied, not transferred: the page draws from them too. */
export function sendShedDecks(decks: ShedDecks): void {
  const message: ToWorker = { type: "shed-decks", decks };
  tileWorker().postMessage(message);
}

function abortError(): Error {
  return new DOMException("the tile was aborted", "AbortError");
}

/** Draw one tile in the worker; aborting cancels it there. */
export function drawInWorker(
  coords: TileCoords,
  params: TileParams,
  signal: AbortSignal,
  transfer: Transferable[] = [],
): Promise<ImageBitmap> {
  if (signal.aborted) {
    return Promise.reject(abortError());
  }
  const tileKey = nextTileKey;
  nextTileKey += 1;
  return new Promise<ImageBitmap>((resolve, reject) => {
    const onAbort = (): void => {
      pending.delete(tileKey);
      const message: ToWorker = { type: "cancel", tileKey };
      tileWorker().postMessage(message);
      reject(abortError());
    };
    signal.addEventListener("abort", onAbort, { once: true });
    pending.set(tileKey, {
      resolve: (bitmap) => {
        signal.removeEventListener("abort", onAbort);
        resolve(bitmap);
      },
      reject: (error) => {
        signal.removeEventListener("abort", onAbort);
        reject(error);
      },
    });
    const message: ToWorker = {
      type: "draw",
      tileKey,
      coords,
      ratio: tileRatio(), // the worker has no window to read a pixel ratio from
      params,
    };
    tileWorker().postMessage(message, transfer);
  });
}

function isAbort(error: unknown): boolean {
  return (error as { name?: string } | null)?.name === "AbortError";
}

// The worker's shaders throw this when their WebGL context drops mid-tile; the next draw makes a new one.
function isContextLoss(error: unknown): boolean {
  return /context was lost/.test((error as Error | null)?.message ?? "");
}

async function drawTile(
  source: Attached,
  coords: TileCoords,
  signal: AbortSignal,
): Promise<ImageBitmap | null> {
  const request = await source.request(coords, signal);
  if (!request) {
    return null;
  }
  try {
    return await drawInWorker(coords, request.params, signal, request.transfer);
  } catch (error) {
    // Transferred buffers are gone, so only a request that handed none over can be sent again.
    if (isContextLoss(error) && !request.transfer?.length) {
      return drawInWorker(coords, request.params, signal);
    } else {
      throw error;
    }
  }
}

// Judged once per burst of tiles, so one failing tile among many doesn't flap the badge.
function settle(
  source: Attached,
  outcome: "answered" | "aborted" | "failed",
): void {
  source.inFlight -= 1;
  if (outcome === "failed") {
    source.errors += 1;
  } else if (outcome === "answered") {
    source.answered += 1;
  }
  if (source.inFlight === 0) {
    source.report?.(source.errors === 0);
    const answered = source.answered > 0;
    source.errors = 0;
    source.answered = 0;
    if (answered) {
      source.onSettled?.();
    }
  }
}

async function loadTile(
  sourceId: string,
  coords: TileCoords,
  abort: AbortController,
): Promise<GetResourceResponse<ImageBitmap | null>> {
  const source = attached.get(sourceId);
  if (source) {
    source.inFlight += 1;
    try {
      const bitmap = await drawTile(source, coords, abort.signal);
      settle(source, "answered");
      if (bitmap) {
        // MapLibre uploads it before the next frame and never closes it.
        requestAnimationFrame(() => bitmap.close());
      }
      return { data: bitmap };
    } catch (error) {
      settle(source, isAbort(error) ? "aborted" : "failed");
      throw error;
    }
  } else {
    return { data: null };
  }
}

async function loadGlyphs(
  path: string,
): Promise<GetResourceResponse<ArrayBuffer>> {
  const [stacks, range] = decodeURIComponent(path).split("/");
  const font = stacks.split(",").find((name) => SHIPPED_FONTS.has(name));
  if (font && SHIPPED_RANGES.has(range.replace(/\.pbf$/, ""))) {
    const response = await fetch(`/fonts/${font}/${range}`);
    if (!response.ok) {
      throw new Error(`glyphs ${font} ${range}: ${response.status}`);
    }
    return { data: await response.arrayBuffer() };
  } else {
    return { data: new ArrayBuffer(0) };
  }
}

const TILE_PATH = /^([^/]+)\/(\d+)\/(\d+)\/(\d+)$/;

/** What a `scenic://` URL asks for: a glyph range, a source's tile, or nothing we answer. */
type ScenicRequest =
  | { kind: "glyphs"; path: string }
  | { kind: "tile"; sourceId: string; coords: TileCoords }
  | null;

/** Read a `scenic://` URL. */
export function parseScenicUrl(url: string): ScenicRequest {
  const prefix = `${SCENIC_PROTOCOL}://`;
  if (!url.startsWith(prefix)) {
    return null;
  }
  const path = url.slice(prefix.length);
  if (path.startsWith("fonts/")) {
    return { kind: "glyphs", path: path.slice("fonts/".length) };
  }
  const match = TILE_PATH.exec(path);
  if (match) {
    const [, sourceId, z, x, y] = match;
    return {
      kind: "tile",
      sourceId,
      coords: { x: Number(x), y: Number(y), z: Number(z) },
    };
  } else {
    return null;
  }
}

function handle(
  { url }: RequestParameters,
  abort: AbortController,
): Promise<GetResourceResponse<ImageBitmap | ArrayBuffer | null>> {
  const request = parseScenicUrl(url);
  if (request === null) {
    return Promise.reject(new Error(`not a scenic tile: ${url}`));
  } else if (request.kind === "glyphs") {
    return loadGlyphs(request.path);
  } else {
    return loadTile(request.sourceId, request.coords, abort);
  }
}

let registered = false;

/** Register the `scenic://` handler with MapLibre, once. */
export function registerScenicProtocol(): void {
  if (!registered) {
    registered = true;
    addProtocol(SCENIC_PROTOCOL, handle as never);
  }
}

/** Draw every tile of a source again; the old pixels stay up until the new ones land. */
export function refreshSource(sourceId: string): void {
  const source = attached.get(sourceId);
  const raster = source?.map.getSource<RasterTileSource>(sourceId);
  raster?.setTiles([tileTemplate(sourceId)]);
}

/** Show or hide style layers. */
export function setLayersVisible(
  map: MapLibreMap,
  layerIds: readonly string[],
  visible: boolean,
): void {
  for (const layerId of layerIds) {
    if (map.getLayer(layerId)) {
      map.setLayoutProperty(
        layerId,
        "visibility",
        visible ? "visible" : "none",
      );
    }
  }
}

/**
 * Answer a style source's tiles with `request`, badging `overlay` in the layers menu when they fail.
 *
 * The source is drawn again at once, so tiles cached from an earlier attach are replaced; `onSettled`
 * hears each time every tile asked for has settled with at least one of them answered, not aborted.
 * Returns the detach, after which its tiles answer empty.
 */
function attachSource(
  map: MapLibreMap,
  sourceId: string,
  request: TileRequest,
  overlay: OverlayId | null,
  onSettled?: () => void,
): () => void {
  const source: Attached = {
    map,
    request,
    inFlight: 0,
    errors: 0,
    answered: 0,
    report: null,
    onSettled: onSettled ?? null,
  };
  const status = overlay ? watchSourceStatus(overlay) : null;
  source.report = status?.report ?? null;
  attached.set(sourceId, source);
  refreshSource(sourceId);
  return () => {
    if (attached.get(sourceId) === source) {
      attached.delete(sourceId);
    }
    source.report = null;
    source.onSettled = null;
    status?.detach();
  };
}

// The theme message goes to the worker whenever it exists, then every live source is drawn again.
subscribeTheme(() => {
  // Not `tileWorker()`, which would start one; told even with no sources, since the worker outlives them.
  if (worker) {
    const message: ToWorker = { type: "theme", theme: currentTheme() };
    worker.postMessage(message);
  }
  for (const sourceId of attached.keys()) {
    refreshSource(sourceId);
  }
});

/** A request drawing every tile from the params current when it is asked. */
export function paramsRequest(params: () => TileParams): TileRequest {
  return () => ({ params: params() });
}

/**
 * Show an overlay image layer whose source shares its id, answering its tiles with `request`.
 *
 * Returns the cleanup, which hides the layer and detaches the source.
 */
export function showImageOverlay(
  map: MapLibreMap,
  sourceId: string,
  request: TileRequest,
  overlay: OverlayId | null,
  onSettled?: () => void,
): () => void {
  const detach = attachSource(map, sourceId, request, overlay, onSettled);
  setLayersVisible(map, [sourceId], true);
  return () => {
    setLayersVisible(map, [sourceId], false);
    detach();
  };
}
