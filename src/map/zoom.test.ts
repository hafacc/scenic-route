import { expect, test } from "bun:test";
import { glZoom, tileZoom } from "./zoom";

// MapLibre's 512 px tiles put every view one level shallower than the app's 256 px tile zoom.
test("a tile zoom is one more than MapLibre's", () => {
  expect(glZoom(16)).toBe(15);
  expect(tileZoom(15)).toBe(16);
  expect(glZoom(14.4)).toBeCloseTo(13.4, 12);
});

test("the two conversions undo each other", () => {
  for (const zoom of [0, 3.25, 11, 14.4, 20]) {
    expect(tileZoom(glZoom(zoom))).toBeCloseTo(zoom, 12);
  }
});
