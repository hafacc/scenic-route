import { expect, test } from "bun:test";
import type { PollenSlot } from "./calendar";
import { fetchPollenFeed, type PollenFeed, seasonsFor } from "./feed";

const OAK: PollenSlot = {
  slot: 7,
  key: "Quercus",
  common: "Oak",
  color: 0,
  count: 1,
  typical: [112, 130, 153],
  mix: 0.1,
};

const FEED: PollenFeed = {
  version: 1,
  city: "nyc",
  year: 2027,
  generated: "2027-03-14",
  heatSum: 212.5,
  normalHeatSum: 240.1,
  dates: { Quercus: [108, 125, 150] },
};

test("the feed's dates count only in the feed's own year", () => {
  expect(seasonsFor(FEED, 2027)(OAK)).toEqual([108, 125, 150]);
  expect(seasonsFor(FEED, 2028)(OAK)).toEqual([112, 130, 153]);
});

test("without a feed, or a key it lacks, the typical dates stand", () => {
  expect(seasonsFor(null, 2027)(OAK)).toEqual([112, 130, 153]);
  expect(seasonsFor(FEED, 2027)({ ...OAK, key: "Acer" })).toEqual([
    112, 130, 153,
  ]);
});

test("a failed read is forgotten, so the next call reads again", async () => {
  const realFetch = globalThis.fetch;
  let reads = 0;
  globalThis.fetch = (async () => {
    reads += 1;
    return reads === 1
      ? new Response(null, { status: 503 })
      : Response.json(FEED);
  }) as typeof fetch;
  try {
    expect(await fetchPollenFeed("nyc")).toBeNull();
    expect(await fetchPollenFeed("nyc")).toEqual(FEED);
    expect(await fetchPollenFeed("nyc")).toEqual(FEED);
  } finally {
    globalThis.fetch = realFetch;
  }
  expect(reads).toBe(2);
});
