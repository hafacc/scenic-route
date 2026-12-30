import { expect, test } from "bun:test";
import { PUBLISHED_KEY } from "../src/basemap/layer";
import { BASEMAP_SOURCE } from "../src/basemap/rules";
import { mapStyle } from "../src/map/style";
import {
  LEFT_OUT_SOURCES,
  LOCAL_HOST,
  nativePaint,
  nativeStyle,
} from "./export-basemap";

test("the apps' style keeps the names above the overlays and the published key", () => {
  const style = nativeStyle("light");
  const ids = style.layers.map((layer) => layer.id);
  const firstName = style.layers.findIndex((layer) => layer.type === "symbol");
  for (const overlay of ["genus", "historic", "subway", "sheds"]) {
    expect(ids.indexOf(overlay)).toBeGreaterThan(0);
    expect(ids.indexOf(overlay)).toBeLessThan(firstName);
  }
  expect(JSON.stringify(style.sources.protomaps)).toContain(
    `key=${PUBLISHED_KEY}`,
  );
  expect(style.glyphs?.startsWith(LOCAL_HOST)).toBe(true);
});

test("every source and layer of the web's style but the left-out ones is kept, in order", () => {
  const web = mapStyle("dark");
  const style = nativeStyle("dark");
  const kept = Object.keys(web.sources).filter(
    (id) => !LEFT_OUT_SOURCES.includes(id),
  );
  expect(Object.keys(style.sources)).toEqual(kept);
  expect(style.layers.map((layer) => layer.id)).toEqual(
    web.layers
      .filter(
        (layer) =>
          !("source" in layer && LEFT_OUT_SOURCES.includes(layer.source)),
      )
      .map((layer) => layer.id),
  );
  expect(style.sources.genus).toBeDefined();
  for (const id of LEFT_OUT_SOURCES) {
    expect(style.sources[id]).toBeUndefined();
  }
});

test("every tile the apps draw themselves is on their local host, by theme", () => {
  for (const theme of ["light", "dark"] as const) {
    const style = nativeStyle(theme);
    for (const [id, source] of Object.entries(style.sources)) {
      if (id !== BASEMAP_SOURCE && "tiles" in source) {
        expect(source.tiles).toEqual([
          `${LOCAL_HOST}/${theme}/${id}/{z}/{x}/{y}`,
        ]);
      }
    }
    expect(JSON.stringify(style)).not.toContain("scenic://");
  }
});

test("GeoJSON sources ship empty, keeping the web's options", () => {
  const style = nativeStyle("light");
  const geojson = Object.entries(style.sources).filter(
    ([, source]) => source.type === "geojson",
  );
  expect(geojson.map(([id]) => id)).toContain("subway-stations");
  for (const [id, source] of geojson) {
    expect(source).toEqual(mapStyle("light").sources[id]);
    expect("data" in source && source.data).toEqual({
      type: "FeatureCollection",
      features: [],
    });
  }
});

test("the two themes differ in paint alone", () => {
  const light = nativeStyle("light");
  const dark = nativeStyle("dark");
  const shape = (style: typeof light) =>
    JSON.stringify({
      sources: style.sources,
      layers: style.layers.map(({ paint: _paint, ...layer }) => layer),
    }).replaceAll("/dark/", "/light/");
  expect(shape(dark)).toBe(shape(light));
});

test("layer opacities fold into the per-feature opacity MapLibre Native reads", () => {
  const fade = ["interpolate", ["linear"], ["zoom"], 12.5, 0, 13, 1];
  expect(
    nativePaint({ "line-color": "#000", "line-layer-opacity": fade }),
  ).toEqual({ "line-color": "#000", "line-opacity": fade });
  expect(
    nativePaint({ "fill-opacity": 0.5, "fill-layer-opacity": 0.4 }),
  ).toEqual({ "fill-opacity": 0.2 });
  expect(() =>
    nativePaint({ "line-opacity": ["get", "a"], "line-layer-opacity": 0.4 }),
  ).toThrow();
  for (const theme of ["light", "dark"] as const) {
    expect(JSON.stringify(nativeStyle(theme))).not.toContain("layer-opacity");
  }
  const historic = nativeStyle("light").layers.find(
    (layer) => layer.id === "historic",
  );
  expect(historic && "paint" in historic && historic.paint).toMatchObject({
    "fill-opacity": 0.45,
  });
});
