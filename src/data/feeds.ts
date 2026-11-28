// The daily and monthly files change without a deploy, so a built shell finds them through one mutable pointer.

import { afterControl } from "../sw/control";
import { hashOf, type UnitHashes, unitOf } from "./units";
import { absent, dataRoot, dataUrl, hashedUrl, hasUnitMap } from "./url";

// The bucket's `live/feeds.json`; the client reads `feeds` alone.
export interface FeedPointer {
  feeds: Record<string, string>;
  previous?: Record<string, string>;
}

let feeds: Promise<UnitHashes> | null = null;
// Set while the routing worker waits for the page's map.
let handOver: ((map: UnitHashes | null) => void) | null = null;

/** The feed pointer's URL. */
export function pointerUrl(): string {
  return `${dataRoot()}live/feeds.json`;
}

async function loadPointer(): Promise<UnitHashes> {
  // After control, so the service worker keeps a copy for offline; a worker reads it only when the page could not.
  if (typeof document !== "undefined") {
    await new Promise<void>(afterControl);
  }
  const url = pointerUrl();
  // Revalidated, since the edge stretches the pointer's five-minute lifetime to four hours.
  const response = await fetch(url, { cache: "no-cache" });
  if (!response.ok) {
    throw new Error(`${url}: ${response.status} ${response.statusText}`);
  }
  return ((await response.json()) as FeedPointer).feeds;
}

// A failed read is forgotten, so the next ask reads again.
function readPointer(): Promise<UnitHashes> {
  const read: Promise<UnitHashes> = loadPointer().catch((error: unknown) => {
    if (feeds === read) {
      feeds = null;
    }
    throw error;
  });
  feeds = read;
  return read;
}

/** The feed map, read once per page or worker. */
export function feedMap(): Promise<UnitHashes> {
  if (!hasUnitMap()) {
    return Promise.resolve({});
  } else {
    return feeds ?? readPointer();
  }
}

/** Make `feedMap` wait for `setFeedMap` rather than read the pointer; the routing worker's start. */
export function awaitFeedMap(): void {
  if (hasUnitMap()) {
    feeds = new Promise<UnitHashes | null>((resolve) => {
      handOver = resolve;
    }).then((map) => map ?? readPointer());
  }
}

/** Hand over the page's feed map, or null when the page could not read the pointer. */
export function setFeedMap(map: UnitHashes | null): void {
  if (handOver !== null) {
    handOver(map);
    handOver = null;
  } else if (map !== null) {
    feeds = Promise.resolve(map);
  }
}

/** A feed file's URL, or null when the pointer has no such unit (a city with no ferry timetable). */
export async function feedUrl(path: string): Promise<string | null> {
  if (!hasUnitMap()) {
    return dataUrl(path);
  } else {
    const hash = hashOf(await feedMap(), unitOf(path));
    return hash === undefined ? null : hashedUrl(hash, path);
  }
}

/** Fetch a feed file through the pointer, re-reading the pointer once if its version is gone. */
export async function fetchFeed(path: string): Promise<Response> {
  const url = await feedUrl(path);
  if (url === null) {
    return absent(path);
  }
  const response = await fetch(url);
  if (response.status !== 404 || !hasUnitMap()) {
    return response;
  }
  // A page open for days holds a pointer whose versions the bucket has since deleted.
  const hash = hashOf(await readPointer().catch(() => ({})), unitOf(path));
  const fresh = hash === undefined ? null : hashedUrl(hash, path);
  if (fresh === null || fresh === url) {
    return response;
  } else {
    return await fetch(fresh);
  }
}
