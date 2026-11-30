import { expect, test } from "bun:test";
import { expression, latest } from "@maplibre/maplibre-gl-style-spec";
import { projectX, projectY, unproject } from "../tiles/mercator";
import { laneRibbons, laneSpacingPx } from "../tiles/polylines";
import { splinePath } from "../tiles/spline";
import {
  densifyLanes,
  LANE_PROPERTY,
  laneFeatures,
  laneOffset,
  ribbonSense,
} from "./lanes";
import { glZoom } from "./zoom";

const SPACINGS = [
  { spacingPx: 3, fullZoom: 15 },
  { spacingPx: 2.5, fullZoom: 14 },
];
const ZOOMS = [10, 11, 11.3, 12.5, 13.75, 14, 14.5, 15, 15.2, 17, 19.9];

function compiled(spacing: (typeof SPACINGS)[number]) {
  const result = expression.createPropertyExpression(
    laneOffset(spacing),
    "line-offset",
    latest.paint_line["line-offset"] as never,
  );
  if (result.result !== "success") {
    throw new Error(JSON.stringify(result.value));
  }
  return result.value;
}

const featureWith = (lane: number) => ({
  type: 1,
  properties: { [LANE_PROPERTY]: lane },
  geometry: [],
});

test("the lane offset is lane x laneSpacingPx at every sampled zoom", () => {
  for (const spacing of SPACINGS) {
    const offset = compiled(spacing);
    for (const zoom of ZOOMS) {
      for (const lane of [-2, 0.5, 3]) {
        expect(
          offset.evaluate({ zoom: glZoom(zoom) }, featureWith(lane) as never),
        ).toBeCloseTo(
          lane * laneSpacingPx(zoom, spacing.spacingPx, spacing.fullZoom),
          9,
        );
      }
    }
  }
});

// MapLibre evaluates a zoom-and-feature value at the tile's whole zoom and the next, then blends
// them by the expression's own interpolation factor, so that path must land on the curve too.
test("the offset blended between whole zooms as MapLibre draws it has no step", () => {
  for (const spacing of SPACINGS) {
    const offset = compiled(spacing) as unknown as {
      evaluate: (globals: { zoom: number }, feature: unknown) => number;
      interpolationFactor: (
        zoom: number,
        lower: number,
        upper: number,
      ) => number;
    };
    for (const zoom of ZOOMS) {
      const lower = Math.floor(glZoom(zoom));
      const atLower = offset.evaluate({ zoom: lower }, featureWith(1));
      const atUpper = offset.evaluate({ zoom: lower + 1 }, featureWith(1));
      const factor = Math.min(
        1,
        Math.max(0, offset.interpolationFactor(glZoom(zoom), lower, lower + 1)),
      );
      expect(atLower + (atUpper - atLower) * factor).toBeCloseTo(
        laneSpacingPx(zoom, spacing.spacingPx, spacing.fullZoom),
        9,
      );
    }
  }
});

function path(lanes: number[]) {
  return {
    lngs: Float64Array.from(lanes, (_, index) => -74 + index * 1e-4),
    lats: Float64Array.from(lanes, () => 40.7),
    lanes: Float64Array.from(lanes),
  };
}

test("a stretch of one lane is one feature and a blend one feature per step", () => {
  const features = laneFeatures(path([0, 0, 0, 0.25, 0.75, 1, 1, 1]), -1, {
    color: "red",
  });
  expect(
    features.map(({ geometry, properties }) => [
      geometry.coordinates.length,
      properties[LANE_PROPERTY],
    ]),
  ).toEqual([
    [3, 0],
    [2, 0.125],
    [2, 0.5],
    [2, 0.875],
    [3, 1],
  ]);
  expect(features.every(({ properties }) => properties.color === "red")).toBe(
    true,
  );
  // Each piece starts where the last ended, so the line has no gap.
  for (let piece = 1; piece < features.length; piece++) {
    expect(features[piece].geometry.coordinates[0]).toEqual(
      features[piece - 1].geometry.coordinates.at(-1) as number[],
    );
  }
});

test("a line with no lane change is a single feature", () => {
  const features = laneFeatures(path([2, 2, 2]), 1, {});
  expect(features).toHaveLength(1);
  expect(features[0].properties[LANE_PROPERTY]).toBe(-2);
});

// An eastward line whose normals point north: left of travel, so MapLibre's offset is negative.
test("the offset's sign follows the ribbon's sense", () => {
  const lngs = Float64Array.of(-74, -73.99, -73.98);
  const lats = Float64Array.of(40.7, 40.7, 40.7);
  const north = { x: Float64Array.of(0, 0, 0), y: Float64Array.of(-1, -1, -1) };
  const south = { x: Float64Array.of(0, 0, 0), y: Float64Array.of(1, 1, 1) };
  expect(ribbonSense(lngs, lats, north.x, north.y)).toBe(1);
  expect(ribbonSense(lngs, lats, south.x, south.y)).toBe(-1);
  // The same line stored westward: north is now its right.
  expect(ribbonSense(lngs.slice().reverse(), lats, north.x, north.y)).toBe(-1);
  const left = laneFeatures(path([1, 1]), 1, {});
  expect(left[0].properties[LANE_PROPERTY]).toBe(-1);
});

// Two routes over one trunk: each drawn where its ribbon puts it, a whole lane apart, on one side each.
test("routes in a trunk come out a lane apart on the sides their ribbons say", () => {
  const zoom = 16;
  const along = (steps: number, reversed: boolean) => {
    const points = Array.from({ length: steps }, (_, step) =>
      unproject(9650 * 256 + step * 40, 12317 * 256, zoom),
    );
    const ordered = reversed ? points.reverse() : points;
    return {
      lngs: Float64Array.from(ordered, ({ lng }) => lng),
      lats: Float64Array.from(ordered, ({ lat }) => lat),
    };
  };
  const lines = [
    { ...along(30, false), route: 0 },
    { ...along(30, true), route: 1 },
  ];
  const ribbons = laneRibbons(lines, {
    cellMeters: 40,
    blendMeters: 250,
    latitude: 40.7,
  });
  // Where the old renderer drew each line mid-trunk, in px north of the track at full zoom.
  const northOf = (index: number): number => {
    const { lanes, normalY } = ribbons[index];
    return -lanes[15] * normalY[15];
  };
  // Where MapLibre will: the feature's offset is to the right of its own direction of travel.
  const drawnNorthOf = (index: number): number => {
    const { lngs, lats } = lines[index];
    const { lanes, normalX, normalY } = ribbons[index];
    const sense = ribbonSense(lngs, lats, normalX, normalY);
    const densified = densifyLanes(lngs, lats, lanes, {
      shape: splinePath,
      zoom: 15,
      cellMeters: 40,
      stepMeters: 10,
      latitude: 40.7,
    });
    const features = laneFeatures(densified, sense, {});
    const middle = features[Math.floor(features.length / 2)];
    const [first, second] = middle.geometry.coordinates;
    const eastward =
      projectX(second[0], 0) - projectX(first[0], 0) > 0 ? 1 : -1;
    // Right of an eastward line is south; right of a westward one is north.
    return -eastward * middle.properties[LANE_PROPERTY];
  };
  expect(Math.abs(northOf(0) - northOf(1))).toBeCloseTo(1, 6);
  expect(drawnNorthOf(0)).toBeCloseTo(northOf(0), 6);
  expect(drawnNorthOf(1)).toBeCloseTo(northOf(1), 6);
});

test("densifying keeps the lanes rising and spaces points about a step apart", () => {
  const lngs = Float64Array.of(-74, -73.99, -73.98);
  const lats = Float64Array.of(40.7, 40.705, 40.7);
  const densified = densifyLanes(lngs, lats, Float64Array.of(0, 1, 2), {
    shape: splinePath,
    zoom: 15,
    cellMeters: 40,
    stepMeters: 10,
    latitude: 40.7,
  });
  // Averaged over half a cell at each end, so off by at most a 40 m window's share of the slope.
  expect(densified.lanes[0]).toBeCloseTo(0, 1);
  expect(densified.lanes.at(-1) as number).toBeCloseTo(2, 1);
  const metersPerUnit = 156_543.033_92 * Math.cos((40.7 * Math.PI) / 180);
  for (let point = 1; point < densified.lngs.length; point++) {
    const meters =
      Math.hypot(
        projectX(densified.lngs[point], 0) -
          projectX(densified.lngs[point - 1], 0),
        projectY(densified.lats[point], 0) -
          projectY(densified.lats[point - 1], 0),
      ) * metersPerUnit;
    // Even parameter steps along a curve are only roughly even in length.
    expect(meters).toBeLessThanOrEqual(10.5);
    expect(densified.lanes[point]).toBeGreaterThanOrEqual(
      densified.lanes[point - 1] - 1e-9,
    );
  }
});

// laneRibbons reads one lane per cell, so a blend arrives as treads and risers.
test("a staircase of lanes comes out as one even slope", () => {
  const lngs = Float64Array.from(
    { length: 41 },
    (_, step) => -74 + step * 5e-5,
  );
  const lats = new Float64Array(41).fill(40.7);
  // A riser every eight vertices, about 34 m: a cell's worth of line.
  const lanes = Float64Array.from(
    lngs,
    (_, vertex) => Math.floor(vertex / 8) / 5,
  );
  const densified = densifyLanes(lngs, lats, lanes, {
    shape: splinePath,
    zoom: 15,
    cellMeters: 34,
    stepMeters: 4,
    latitude: 40.7,
  });
  const middle = densified.lanes.slice(20, -20);
  const rises = middle.slice(1).map((lane, index) => lane - middle[index]);
  // Every step climbs, and none is more than twice the mean: no tread, no riser.
  const mean = ((middle.at(-1) as number) - middle[0]) / rises.length;
  for (const rise of rises) {
    expect(rise).toBeGreaterThan(0);
    expect(rise).toBeLessThan(2 * mean);
  }
});
