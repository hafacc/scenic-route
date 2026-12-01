import {
  addProtocol,
  type GetResourceResponse,
  type Map as MapLibreMap,
  type RasterTileSource,
  type RequestParameters,
  type VectorTileSource,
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
  VectorTileParams,
} from "./protocol";
import { tileRatio } from "./raster";
import type { ShedDecks } from "./shed-decks";
import type { TileOutput } from "./tile-queue";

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

/** The tile URL template of an overlay source; a later `version` names the same tiles drawn again. */
export function tileTemplate(sourceId: string, version = 0): string {
  const template = `${SCENIC_PROTOCOL}://${sourceId}/{z}/{x}/{y}`;
  return version === 0 ? template : `${template}?v=${version}`;
}

/** What the worker draws one tile from, and buffers handed over with it. */
interface DrawRequest {
  params: TileParams;
  transfer?: Transferable[];
}

/** Decides what a tile draws; null answers an empty tile. */
type TileRequest = (
  coords: TileCoords,
  signal: AbortSignal,
) => DrawRequest | null | Promise<DrawRequest | null>;

/**
 * Answers a vector source's tile with an encoded vector tile (see ./vector-tile); null answers it empty.
 *
 * Asked once per tile until the source is refreshed: MapLibre redraws deeper zooms from the same tile.
 */
export type VectorTileRequest = (
  coords: TileCoords,
  signal: AbortSignal,
) => Uint8Array | null | Promise<Uint8Array | null>;

/** A request answering empty for a tile wholly outside `bounds`. */
export function withinBounds<Answer>(
  bounds: CityBounds,
  request: (coords: TileCoords, signal: AbortSignal) => Answer | null,
): (coords: TileCoords, signal: AbortSignal) => Answer | null {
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
  load: (coords: TileCoords, signal: AbortSignal) => Promise<TileOutput | null>;
  // Encoded tiles by z/x/y for a vector source, which MapLibre asks for again at every deeper zoom.
  encoded: Map<string, SharedTile> | null;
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
  resolve: (output: TileOutput) => void;
  reject: (error: Error) => void;
}

// One encode shared by every request for its tile; aborted once all of them are, unless it finished.
interface SharedTile {
  bytes: Promise<Uint8Array | null>;
  abort: AbortController;
  waiting: number;
  settled: boolean;
}

// Tiles in view at one level, with room for a pan; each source keeps its own.
const ENCODED_CACHE_LIMIT = 64;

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
        const output = data.bitmap ?? data.bytes;
        if (!entry) {
          data.bitmap?.close();
        } else if (output) {
          entry.resolve(output);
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

/** Hand over the streets walked, which `walks` tiles asked for after this draw. */
export function sendWalkLines(lines: Float64Array<ArrayBuffer>): void {
  const message: ToWorker = { type: "walk-lines", lines };
  tileWorker().postMessage(message, [lines.buffer]);
}

function abortError(): Error {
  return new DOMException("the tile was aborted", "AbortError");
}

function askWorker(
  coords: TileCoords,
  params: TileParams,
  signal: AbortSignal,
  transfer: Transferable[],
): Promise<TileOutput> {
  if (signal.aborted) {
    return Promise.reject(abortError());
  }
  const tileKey = nextTileKey;
  nextTileKey += 1;
  return new Promise<TileOutput>((resolve, reject) => {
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

/** Draw one tile in the worker; aborting cancels it there. */
function drawInWorker(
  coords: TileCoords,
  params: TileParams,
  signal: AbortSignal,
  transfer: Transferable[] = [],
): Promise<ImageBitmap> {
  return askWorker(coords, params, signal, transfer) as Promise<ImageBitmap>;
}

/** Encode one vector tile in the worker; aborting cancels it there. */
async function encodeInWorker(
  coords: TileCoords,
  params: VectorTileParams,
  signal: AbortSignal,
): Promise<Uint8Array> {
  const bytes = await askWorker(coords, params, signal, []);
  return new Uint8Array(bytes as ArrayBuffer);
}

/** A vector request encoding every tile in the worker from the params current when it is asked. */
export function workerVectorRequest(
  params: () => VectorTileParams,
): VectorTileRequest {
  return (coords, signal) => encodeInWorker(coords, params(), signal);
}

function isAbort(error: unknown): boolean {
  return (error as { name?: string } | null)?.name === "AbortError";
}

// The worker's shaders throw this when their WebGL context drops mid-tile; the next draw makes a new one.
function isContextLoss(error: unknown): boolean {
  return /context was lost/.test((error as Error | null)?.message ?? "");
}

async function drawTile(
  request: TileRequest,
  coords: TileCoords,
  signal: AbortSignal,
): Promise<ImageBitmap | null> {
  const drawn = await request(coords, signal);
  if (!drawn) {
    return null;
  }
  try {
    return await drawInWorker(coords, drawn.params, signal, drawn.transfer);
  } catch (error) {
    // Transferred buffers are gone, so only a request that handed none over can be sent again.
    if (isContextLoss(error) && !drawn.transfer?.length) {
      return drawInWorker(coords, drawn.params, signal);
    } else {
      throw error;
    }
  }
}

function rejectOnAbort<Value>(
  promise: Promise<Value>,
  signal: AbortSignal,
  onAbort: () => void,
): Promise<Value> {
  return new Promise<Value>((resolve, reject) => {
    const aborted = (): void => {
      onAbort();
      reject(abortError());
    };
    if (signal.aborted) {
      aborted();
      return;
    }
    signal.addEventListener("abort", aborted, { once: true });
    promise.then(
      (value) => {
        signal.removeEventListener("abort", aborted);
        resolve(value);
      },
      (error: unknown) => {
        signal.removeEventListener("abort", aborted);
        reject(error);
      },
    );
  });
}

// Each answer is a copy: MapLibre transfers the buffer to its worker, which would empty the cached one.
async function encodedTile(
  encoded: Map<string, SharedTile>,
  request: VectorTileRequest,
  coords: TileCoords,
  signal: AbortSignal,
): Promise<ArrayBuffer> {
  const key = `${coords.z}/${coords.x}/${coords.y}`;
  let shared = encoded.get(key);
  if (shared) {
    encoded.delete(key);
    encoded.set(key, shared);
  } else {
    const abort = new AbortController();
    const entry: SharedTile = {
      bytes: Promise.resolve()
        .then(() => request(coords, abort.signal))
        .then(
          (bytes) => {
            entry.settled = true;
            return bytes;
          },
          (error: unknown) => {
            entry.settled = true;
            if (encoded.get(key) === entry) {
              encoded.delete(key);
            }
            throw error;
          },
        ),
      abort,
      waiting: 0,
      settled: false,
    };
    shared = entry;
    encoded.set(key, entry);
    while (encoded.size > ENCODED_CACHE_LIMIT) {
      const [oldest] = encoded.keys();
      encoded.delete(oldest);
    }
  }
  const entry = shared;
  entry.waiting += 1;
  const bytes = await rejectOnAbort(entry.bytes, signal, () => {
    entry.waiting -= 1;
    if (entry.waiting === 0 && !entry.settled) {
      entry.abort.abort();
      if (encoded.get(key) === entry) {
        encoded.delete(key);
      }
    }
  });
  entry.waiting -= 1;
  return bytes ? bytes.slice().buffer : new ArrayBuffer(0);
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

// Kept after a detach: MapLibre cannot parse a vector tile answered with no data at all.
const vectorSources = new Set<string>();

async function loadTile(
  sourceId: string,
  coords: TileCoords,
  abort: AbortController,
): Promise<GetResourceResponse<TileOutput | null>> {
  const source = attached.get(sourceId);
  if (source) {
    source.inFlight += 1;
    try {
      const output = await source.load(coords, abort.signal);
      settle(source, "answered");
      if (output && !(output instanceof ArrayBuffer)) {
        // MapLibre uploads it before the next frame and never closes it.
        requestAnimationFrame(() => output.close());
      }
      return { data: output };
    } catch (error) {
      settle(source, isAbort(error) ? "aborted" : "failed");
      throw error;
    }
  } else {
    return { data: vectorSources.has(sourceId) ? new ArrayBuffer(0) : null };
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

const TILE_PATH = /^([^/]+)\/(\d+)\/(\d+)\/(\d+)(?:\?v=\d+)?$/;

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
): Promise<GetResourceResponse<TileOutput | null>> {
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

// MapLibre's worker keeps the pieces it slices from a vector tile by URL, so a vector source is drawn
// again under a new one or the pieces it cut from the old tile come back.
const vectorVersions = new Map<string, number>();

/** Draw or encode every tile of a source again; the old ones stay up until the new ones land. */
export function refreshSource(sourceId: string): void {
  const source = attached.get(sourceId);
  let version = 0;
  if (source?.encoded) {
    source.encoded.clear();
    version = (vectorVersions.get(sourceId) ?? 0) + 1;
    vectorVersions.set(sourceId, version);
  }
  const tiled = source?.map.getSource<RasterTileSource | VectorTileSource>(
    sourceId,
  );
  tiled?.setTiles([tileTemplate(sourceId, version)]);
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
  return attach(
    map,
    sourceId,
    (coords, signal) => drawTile(request, coords, signal),
    null,
    overlay,
    onSettled,
  );
}

/**
 * Answer a style vector source's tiles with `request`, as `attachSource` does an image source's.
 *
 * Each tile is asked for once and its bytes kept until `refreshSource`, which asks again; a theme flip
 * does not, since a vector layer's colors are in the style.
 */
function attachVectorSource(
  map: MapLibreMap,
  sourceId: string,
  request: VectorTileRequest,
  overlay: OverlayId | null,
  onSettled?: () => void,
): () => void {
  vectorSources.add(sourceId);
  const encoded = new Map<string, SharedTile>();
  return attach(
    map,
    sourceId,
    (coords, signal) => encodedTile(encoded, request, coords, signal),
    encoded,
    overlay,
    onSettled,
  );
}

function attach(
  map: MapLibreMap,
  sourceId: string,
  load: Attached["load"],
  encoded: Attached["encoded"],
  overlay: OverlayId | null,
  onSettled: (() => void) | undefined,
): () => void {
  const source: Attached = {
    map,
    load,
    encoded,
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
    encoded?.clear();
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
  for (const [sourceId, source] of attached) {
    if (!source.encoded) {
      refreshSource(sourceId);
    }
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

/**
 * Show a vector overlay's layers, answering their source's tiles with `request`.
 *
 * Returns the cleanup, which hides the layers and detaches the source.
 */
export function showVectorOverlay(
  map: MapLibreMap,
  sourceId: string,
  layerIds: readonly string[],
  request: VectorTileRequest,
  overlay: OverlayId | null,
  onSettled?: () => void,
): () => void {
  const detach = attachVectorSource(map, sourceId, request, overlay, onSettled);
  setLayersVisible(map, layerIds, true);
  return () => {
    setLayersVisible(map, layerIds, false);
    detach();
  };
}
