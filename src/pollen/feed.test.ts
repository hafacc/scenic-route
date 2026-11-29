import { expect, test } from "bun:test";
import type { PollenSlot } from "./calendar";
import { type PollenFeed, seasonsFor } from "./feed";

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
