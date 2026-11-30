import { expect, test } from "bun:test";
import { validateStyleMin } from "@maplibre/maplibre-gl-style-spec";
import { mapStyle, paintChanges } from "./style";

const withoutPaint = (style: ReturnType<typeof mapStyle>) =>
  style.layers.map(({ paint: _paint, ...rest }) => rest);

test("the two themes differ in paint values only", () => {
  const light = mapStyle("light");
  const dark = mapStyle("dark");
  expect(withoutPaint(dark)).toEqual(withoutPaint(light));
  expect(dark.sources).toEqual(light.sources);
  expect(paintChanges(light, dark).length).toBeGreaterThan(0);
});

test("both themes are valid styles", () => {
  expect(validateStyleMin(mapStyle("light"))).toEqual([]);
  expect(validateStyleMin(mapStyle("dark"))).toEqual([]);
});

test("no boundary layer is drawn", () => {
  const boundaries = mapStyle("light").layers.filter(
    (layer) =>
      "source-layer" in layer && layer["source-layer"] === "boundaries",
  );
  expect(boundaries).toEqual([]);
});

test("names sit above every overlay", () => {
  const { layers } = mapStyle("light");
  const lastOverlay = layers.findLastIndex((layer) => layer.type === "raster");
  const firstName = layers.findIndex((layer) => layer.type === "symbol");
  expect(firstName).toBeGreaterThan(lastOverlay);
});
