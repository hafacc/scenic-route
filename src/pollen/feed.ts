// This year's flowering dates from the daily job (scripts/pollen.ts), read once per city; a failed
// read is silent and the typical dates stand.

import { fetchFeed } from "../data/feeds";
import type { PollenSlot, Season } from "./calendar";

// public/pollen/<city>.json, as scripts/pollen.ts writes it.
export interface PollenFeed {
  version: 1;
  city: string;
  year: number;
  generated: string;
  heatSum: number;
  normalHeatSum: number;
  dates: Record<string, Season>;
}

const feeds = new Map<string, PollenFeed | null>();
const listeners = new Set<() => void>();

function parse(value: unknown): PollenFeed | null {
  const feed = value as PollenFeed | null;
  return feed?.version === 1 &&
    typeof feed.year === "number" &&
    typeof feed.dates === "object" &&
    feed.dates !== null
    ? feed
    : null;
}

const reads = new Map<string, Promise<PollenFeed | null>>();

// The city's read, shared by the map and the router; null when it can't be read, which is forgotten
// so a later call reads again.
export function fetchPollenFeed(city: string): Promise<PollenFeed | null> {
  let read = reads.get(city);
  if (read === undefined) {
    const started: Promise<PollenFeed | null> = fetchFeed(`pollen/${city}.json`)
      .then((response) => (response.ok ? response.json() : null))
      .then(
        (value: unknown) => parse(value),
        () => null,
      )
      .then((feed) => {
        if (feed === null && reads.get(city) === started) {
          reads.delete(city);
        }
        return feed;
      });
    read = started;
    reads.set(city, read);
  }
  return read;
}

// Starts the city's read; later calls do nothing until it fails.
export function loadPollenFeed(city: string): void {
  if (feeds.has(city)) {
    return;
  }
  feeds.set(city, null);
  fetchPollenFeed(city).then((feed) => {
    if (feed) {
      feeds.set(city, feed);
      for (const listener of listeners) {
        listener();
      }
    } else {
      feeds.delete(city);
    }
  });
}

// The city's feed, or null until it has been read or when it can't be.
export function getPollenFeed(city: string): PollenFeed | null {
  return feeds.get(city) ?? null;
}

// Calls `listener` when a feed arrives; returns the unsubscribe.
export function subscribePollenFeed(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

// Each slot's season in `year`: the feed's dates when it is that year's, the typical ones otherwise.
export function seasonsFor(
  feed: PollenFeed | null,
  year: number,
): (slot: PollenSlot) => Season {
  return (slot) => {
    const dated = feed?.year === year ? feed.dates[slot.key] : undefined;
    return dated ?? slot.typical;
  };
}
