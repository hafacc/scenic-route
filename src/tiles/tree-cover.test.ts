import { expect, test } from "bun:test";
import {
  coverRamp,
  RASTER_MAX_ZOOM,
  RASTER_MIN_ZOOM,
  STROKE_MIN_ZOOM,
} from "./tree-cover";

test("the pyramid stops one level short of where the strokes start", () => {
  expect(STROKE_MIN_ZOOM).toBe(14);
  expect(RASTER_MAX_ZOOM).toBe(13);
  expect(RASTER_MIN_ZOOM).toBeLessThan(RASTER_MAX_ZOOM);
});

test("the pyramid is drawn in the layer's one color, its alpha the tile's and nothing else", () => {
  const ramp = coverRamp("#56705c");
  expect(ramp.stops).toEqual([{ red: 0x56, green: 0x70, blue: 0x5c }]);
  expect([ramp.value, ramp.alpha]).toEqual(["alpha", "alpha"]);
  expect([ramp.alphaFull, ramp.alphaCurve, ramp.maxAlpha]).toEqual([1, 1, 1]);
});
