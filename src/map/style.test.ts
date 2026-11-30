import { expect, test } from "bun:test";
import { validateStyleMin } from "@maplibre/maplibre-gl-style-spec";
import { BASEMAP_SOURCE } from "../basemap/rules";
import { POINT_OVERLAYS, pointLayerId, pointNameLayerId } from "./points";
import { STATION_LAYERS } from "./stations";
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

test("basemap names sit above every overlay, and overlay names above them", () => {
  const { layers } = mapStyle("light");
  const isBasemapName = (layer: (typeof layers)[number]) =>
    layer.type === "symbol" && layer.source === BASEMAP_SOURCE;
  const firstBasemapName = layers.findIndex(isBasemapName);
  const lastBasemapName = layers.findLastIndex(isBasemapName);
  const overlayNames = [
    ...POINT_OVERLAYS.map(({ id }) => pointNameLayerId(id)),
    STATION_LAYERS.names,
  ].map((id) => layers.findIndex((layer) => layer.id === id));
  const lastMarker = Math.max(
    ...[
      ...POINT_OVERLAYS.map(({ id }) => pointLayerId(id)),
      STATION_LAYERS.dots,
      STATION_LAYERS.bullets,
      "subway",
    ].map((id) => layers.findIndex((layer) => layer.id === id)),
  );
  expect(firstBasemapName).toBeGreaterThan(lastMarker);
  for (const index of overlayNames) {
    expect(index).toBeGreaterThan(lastBasemapName);
  }
});
