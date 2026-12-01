// Pure URL rules for the service worker; it caches what the page asks for and never fetches itself.

import { hashOf, isFeedPath, type UnitHashes, unitOf } from "../data/units";
import { APP_PAGES, LENSES_PAGE, SHELL_EXTRAS } from "../pages";

// Routing is its own store so a long clock scrub filling the overlay store can't evict the graph.
export type Store = "shell" | "routing" | "overlay";

// Protomaps' terms allow keeping tiles; only those over a city are kept, not ocean pans.
const BASEMAP_HOST = "api.protomaps.com";
const BASEMAP_TILE = /^\/tiles\/v\d+\/(\d+)\/(\d+)\/(\d+)\.[a-z]+$/;

export interface CityBounds {
  west: number;
  south: number;
  east: number;
  north: number;
}

// Compared as boxes, so a low-zoom tile covering a city is kept for zooming in from.
export function coversACity(
  path: string,
  cities: readonly CityBounds[],
): boolean {
  const match = BASEMAP_TILE.exec(`/${path}`);
  if (!match) {
    return false;
  }
  const [zoom, x, y] = match.slice(1).map(Number);
  const span = 2 ** zoom;
  if (x < 0 || y < 0 || x >= span || y >= span) {
    return false;
  }
  const west = (x / span) * 360 - 180;
  const east = ((x + 1) / span) * 360 - 180;
  // Web Mercator: latitude is the inverse Gudermannian of the row, and y counts down from the north.
  const latitude = (row: number): number =>
    (Math.atan(Math.sinh(Math.PI * (1 - (2 * row) / span))) * 180) / Math.PI;
  const north = latitude(y);
  const south = latitude(y + 1);
  return cities.some(
    (city) =>
      west < city.east &&
      east > city.west &&
      south < city.north &&
      north > city.south,
  );
}

// The wind forecast the pollen layer reads; kept so the tail still draws offline.
const WEATHER_HOST = "api.weather.gov";
/** A stored forecast younger than this answers without asking the network. */
export const WEATHER_FRESH_MS = 60 * 60 * 1000;
/** The header a stored forecast carries its storing time in. */
export const STORED_AT = "x-scenic-stored-at";

// Read once into memory, so their read times never move and LRU would evict them first.
const KEPT_DIRS = [
  "routing/",
  "addresses/",
  "search/",
  "sheds/",
  "ferry-schedule/",
  "transit-schedule/",
  "pollen/",
];

// Every page's path and file, plus src/pages.ts extras, which the precache is built from too.
const SHELL_FILES = [
  ...APP_PAGES.flatMap((page) => [page.path, page.file]),
  ...SHELL_EXTRAS,
];
const SHELL_DIRS = ["_app/", "icons/", "licenses/", "fonts/"];

// Everything unknown, 404 included, gets the root document, which is the app's not-found page.
export function pageFor(path: string): string {
  const page = APP_PAGES.find(
    (entry) => entry.path === path || entry.file === path,
  );
  return page ? page.file : LENSES_PAGE.file;
}

// Null leaves the request alone, with no `respondWith`.
export interface Filed {
  path: string;
  store: Store;
  // Network first; only the feed pointer changes under one URL.
  fresh: boolean;
  // The basemap key rides in the query string, so keying by full URL would orphan tiles on rotation.
  cacheKey?: string;
  // The unit hash a data URL names.
  hash?: string;
  // A stored copy younger than this many milliseconds answers alone; older, the network goes first.
  freshForMs?: number;
}

// The pointer the feeds are found through, under the data root.
export const POINTER_PATH = "live/feeds.json";

/** A data URL's hash and path, or null for anything else. */
export function dataKey(
  url: string,
  dataRoot: string,
): { hash: string; path: string } | null {
  const target = new URL(url);
  const prefix = `${dataRoot}d/`;
  const bare = `${target.origin}${target.pathname}`;
  if (!bare.startsWith(prefix)) {
    return null;
  }
  const rest = bare.slice(prefix.length);
  const slash = rest.indexOf("/");
  return slash <= 0 || slash === rest.length - 1
    ? null
    : { hash: rest.slice(0, slash), path: rest.slice(slash + 1) };
}

function isPointer(target: URL, dataRoot: string): boolean {
  return `${target.origin}${target.pathname}` === `${dataRoot}${POINTER_PATH}`;
}

// `dataRoot` is where the shell reads data, absolute and ending in a slash; the site's own root by default.
export function fileRequest(
  url: string,
  scope: string,
  cities: readonly CityBounds[] = [],
  dataRoot: string = scope,
): Filed | null {
  const target = new URL(url);
  if (target.host === BASEMAP_HOST) {
    const path = target.pathname.replace(/^\//, "");
    return coversACity(path, cities)
      ? {
          path,
          store: "overlay",
          fresh: false,
          cacheKey: `${target.origin}/${path}`,
        }
      : null;
  }
  if (target.host === WEATHER_HOST) {
    const path = target.pathname.replace(/^\//, "");
    return {
      path,
      store: "routing",
      fresh: false,
      cacheKey: `${target.origin}/${path}`,
      freshForMs: WEATHER_FRESH_MS,
    };
  }
  const data = dataKey(url, dataRoot);
  if (data) {
    return {
      ...data,
      store: KEPT_DIRS.some((dir) => data.path.startsWith(dir))
        ? "routing"
        : "overlay",
      fresh: false,
    };
  }
  if (isPointer(target, dataRoot)) {
    return { path: POINTER_PATH, store: "routing", fresh: true };
  }
  const root = new URL(scope);
  if (
    target.origin !== root.origin ||
    !target.pathname.startsWith(root.pathname)
  ) {
    return null;
  }
  // Not the href, or every share link's `#at=` would get its own cache entry.
  const path = target.pathname.slice(root.pathname.length);
  if (path === "sw.js") {
    return null; // or a deploy could never replace the worker
  }
  if (
    SHELL_FILES.includes(path) ||
    SHELL_DIRS.some((dir) => path.startsWith(dir))
  ) {
    return { path, store: "shell", fresh: false };
  }
  // No data lives on the site's origin.
  return null;
}

// Read once into memory, so its read time never moves and LRU would evict it first.
export function isGraph(path: string): boolean {
  return /^routing\/[^/]+\.bin$/.test(path);
}

// The record of what the caches held from before unit hashes were in the URL; it vouches for nothing now.
const OLD_STAMPS = "__sw/stamps";

/**
 * A unit this shell no longer names; feeds, the pointer, the basemap and the worker's own markers
 * outlive a deploy.
 */
export function outdated(
  url: string,
  scope: string,
  dataRoot: string,
  units: UnitHashes,
): boolean {
  const data = dataKey(url, dataRoot);
  if (data) {
    return (
      !isFeedPath(data.path) && hashOf(units, unitOf(data.path)) !== data.hash
    );
  }
  const target = new URL(url);
  // The size cap ages basemap tiles and forecasts out; no deploy changes them.
  if (
    isPointer(target, dataRoot) ||
    target.host === BASEMAP_HOST ||
    target.host === WEATHER_HOST
  ) {
    return false;
  }
  const root = new URL(scope);
  if (
    target.origin === root.origin &&
    target.pathname.startsWith(root.pathname)
  ) {
    const path = target.pathname.slice(root.pathname.length);
    // Every other same-origin entry is a copy from before the data moved off the site.
    return !path.startsWith("__sw/") || path === OLD_STAMPS;
  }
  return true;
}

/** Whether a URL is a basemap tile. */
export function isBasemap(url: string): boolean {
  return new URL(url).host === BASEMAP_HOST;
}

/**
 * Feed copies the pointer no longer names, which would otherwise pile up a day's file at a time;
 * each stays until a copy the pointer names of the same file is stored, so a timetable still
 * plans offline while its successor hasn't come.
 */
export function staleFeeds(
  urls: readonly string[],
  dataRoot: string,
  pointed: ReadonlySet<string>,
): string[] {
  const copies = urls.flatMap((url) => {
    const data = dataKey(url, dataRoot);
    return data !== null && isFeedPath(data.path) ? [{ url, ...data }] : [];
  });
  const replaced = new Set(
    copies.filter(({ hash }) => pointed.has(hash)).map(({ path }) => path),
  );
  return copies
    .filter(({ hash, path }) => !pointed.has(hash) && replaced.has(path))
    .map(({ url }) => url);
}

/** A stored copy of the feed file `path` under any hash, for when every named copy failed. */
export function anyFeedCopy(
  urls: readonly string[],
  dataRoot: string,
  path: string,
): string | undefined {
  return urls.find((url) => dataKey(url, dataRoot)?.path === path);
}

/** Whether a copy stored at `storedAt` (ms, or null when unknown) may answer without the network. */
export function storedIsFresh(
  storedAt: number | null,
  nowMs: number,
  freshForMs: number,
): boolean {
  return (
    storedAt !== null && nowMs - storedAt >= 0 && nowMs - storedAt < freshForMs
  );
}

// Past half the cache, deleting it whole beats a delete per entry.
export function dropsMost(doomed: number, total: number): boolean {
  return doomed > 0 && doomed * 2 > total;
}

export function chunked<Item>(items: readonly Item[], size: number): Item[][] {
  const chunks: Item[][] = [];
  for (let start = 0; start < items.length; start += size) {
    chunks.push(items.slice(start, start + size));
  }
  return chunks;
}

interface ScriptCache {
  match(request: Request): Promise<Response | undefined>;
  put(request: Request, response: Response): Promise<void>;
}

// The pointer and worker scripts are under 400 KB, so a working connection sends headers well inside this, and a false alarm costs one stale read.
export const NETWORK_WAIT_MS = 3000;

interface FreshOptions {
  limitMs?: number;
  // A 404 reaches the page rather than the stored copy, for a caller that looks the URL up again.
  goneWins?: boolean;
}

// Network first, keeping a copy; the copy answers offline, on a stalled network, or once a deploy has taken the hashed file away.
export async function freshThenStored(
  request: Request,
  load: (request: Request) => Promise<Response>,
  cache: ScriptCache,
  keep: (stored: Promise<void>) => void,
  { limitMs = NETWORK_WAIT_MS, goneWins = false }: FreshOptions = {},
): Promise<Response> {
  // Settled either way, so a rejection during the cache lookup is not unhandled.
  const network = load(request).then(
    (response) => ({ response, failure: undefined }),
    (failure: unknown) => ({ response: null, failure }),
  );
  const stored = await cache.match(request).catch(() => undefined);
  // With nothing stored there is nothing better to serve, so the network is waited on however long.
  if (stored && (await stalls(network, limitMs))) {
    // The fetch carries on, so a slow connection still refreshes the copy for next time.
    keep(
      network.then(({ response }) =>
        response?.ok ? cache.put(request, response) : undefined,
      ),
    );
    return stored;
  }
  const { response, failure } = await network;
  if (response?.ok) {
    keep(cache.put(request, response.clone()));
    return response;
  }
  if (stored && !(goneWins && response?.status === 404)) {
    return stored;
  } else if (response) {
    return response;
  } else {
    throw failure;
  }
}

// Whether `limitMs` passes before the network settles; headers settle it, a body may still be arriving.
async function stalls(
  network: Promise<unknown>,
  limitMs: number,
): Promise<boolean> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const limit = new Promise<true>((resolve) => {
    timer = setTimeout(resolve, limitMs, true);
  });
  try {
    return await Promise.race([network.then(() => false), limit]);
  } finally {
    clearTimeout(timer);
  }
}
