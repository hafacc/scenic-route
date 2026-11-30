import { expect, test } from "bun:test";
import { validateStyleMin } from "@maplibre/maplibre-gl-style-spec";
import { FERRY_COLOR } from "../overlays/colors";
import { lineColor } from "../overlays/line-colors";
import type { DrawStep } from "../routing/route-drawing";
import {
  type RouteBand,
  routeFeatures,
  routeLayers,
  routeWidth,
} from "./route";
import { glZoom } from "./zoom";

function step(mode: DrawStep["mode"], ...points: [number, number][]): DrawStep {
  return {
    lngs: Float64Array.from(points.map(([lng]) => lng)),
    lats: Float64Array.from(points.map(([, lat]) => lat)),
    mode,
  };
}

const BAND: RouteBand = {
  steps: [
    step("walk", [-74, 40.7], [-74.001, 40.701]),
    step({ color: "#ee352e" }, [-74.001, 40.701], [-74.01, 40.71]),
    step("transfer", [-74.01, 40.71], [-74.011, 40.71]),
    step("walk", [-74.011, 40.71], [-74.012, 40.711]),
    step("ferry", [-74.012, 40.711], [-74.02, 40.72]),
  ],
  color: "#334155",
  selected: true,
};

test("pieces of one color become one feature, each with the theme's color", () => {
  const { features } = routeFeatures([BAND], null, [], "dark");
  const lines = features.map(({ geometry, properties }) => ({
    kind: properties.kind,
    color: properties.color,
    pieces:
      geometry.type === "MultiLineString" ? geometry.coordinates.length : 1,
  }));
  expect(lines).toEqual([
    { kind: "line", color: "#334155", pieces: 2 },
    { kind: "line", color: lineColor("#ee352e", "dark"), pieces: 1 },
    { kind: "transfer", color: "#334155", pieces: 1 },
    { kind: "line", color: FERRY_COLOR.dark, pieces: 1 },
  ]);
  expect(features[0].geometry.coordinates[0]).toEqual([
    [-74, 40.7],
    [-74.001, 40.701],
  ]);
});

test("an alternative is its own band, with a tap line carrying its index", () => {
  const alternative: RouteBand = { ...BAND, color: "#0ea5e9", selected: false };
  const { features } = routeFeatures(
    [alternative],
    { from: { lat: 40.7, lng: -74 }, to: { lat: 40.7001, lng: -74.0002 } },
    [{ lats: [40.7, 40.71], lngs: [-74, -74.01], index: 2, color: "#0ea5e9" }],
    "light",
  );
  expect(features[0].properties.kind).toBe("connector");
  expect(
    features
      .filter(({ properties }) => properties.kind === "line")
      .every(({ properties }) => properties.band === "alt"),
  ).toBe(true);
  const hit = features.at(-1);
  expect(hit?.properties).toEqual({
    kind: "hit",
    band: "alt",
    color: "#0ea5e9",
    index: 2,
  });
});

test("the width grows 1.3x a level from 4.5 px at tile zoom 16, floored at 2.5 px", () => {
  const [, , , ...stops] = routeWidth(1) as number[];
  const at = new Map<number, number>();
  for (let index = 0; index < stops.length; index += 2) {
    at.set(stops[index], stops[index + 1]);
  }
  expect(at.get(glZoom(16))).toBeCloseTo(4.5, 9);
  expect(at.get(glZoom(18))).toBeCloseTo(4.5 * 1.3 ** 2, 9);
  expect(Math.min(...at.values())).toBeCloseTo(2.5, 9);
});

test("the route's layers are a valid style", () => {
  const errors = validateStyleMin({
    version: 8,
    sources: {
      route: {
        type: "geojson",
        data: { type: "FeatureCollection", features: [] },
      },
    },
    layers: routeLayers(),
  });
  expect(errors).toEqual([]);
});
