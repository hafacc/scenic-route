import { expect, test } from "bun:test";
import type { Polygon as GeoPolygon, MultiPolygon, Position } from "geojson";
import { encodePolygons } from "../../scripts/geometry";
import type { Polygon } from "../../scripts/overpass";
import {
  areaFeatures,
  decodePolygons,
  historicLayers,
  industrialLayer,
} from "./areas";

// Runs the real encoder (scripts/geometry.ts) into the real decoder, so a one-sided change fails.

const QUANTIZATION_DEG = 2e-6; // a coordinate survives the 1e-6 quantization to within a step

function square(west: number, south: number, size: number): Polygon {
  return [
    [
      { lng: west, lat: south },
      { lng: west + size, lat: south },
      { lng: west + size, lat: south + size },
      { lng: west, lat: south + size },
    ],
  ];
}

function encoded(polygons: readonly Polygon[]): ArrayBuffer {
  const bytes = encodePolygons("INDL", 1, polygons);
  return bytes.buffer.slice(
    bytes.byteOffset,
    bytes.byteOffset + bytes.byteLength,
  ) as ArrayBuffer;
}

function signedArea(ring: readonly Position[]): number {
  let doubled = 0;
  for (let vertex = 0; vertex + 1 < ring.length; vertex++) {
    doubled +=
      ring[vertex][0] * ring[vertex + 1][1] -
      ring[vertex + 1][0] * ring[vertex][1];
  }
  return doubled / 2;
}

const HOLED: Polygon = [
  ...square(-74.01, 40.67, 0.004),
  ...square(-74.009, 40.671, 0.001),
];

test("every polygon comes back with its rings", () => {
  const source = [square(-73.93, 40.72, 0.002), HOLED];
  const polygons = decodePolygons(encoded(source));
  expect(polygons.length).toBe(source.length);
  for (let index = 0; index < source.length; index++) {
    expect(polygons[index].length).toBe(source[index].length);
    for (let ring = 0; ring < source[index].length; ring++) {
      const { lngs, lats } = polygons[index][ring];
      expect(lngs.length).toBe(source[index][ring].length);
      for (let vertex = 0; vertex < lngs.length; vertex++) {
        const point = source[index][ring][vertex];
        expect(Math.abs(lngs[vertex] - point.lng)).toBeLessThan(
          QUANTIZATION_DEG,
        );
        expect(Math.abs(lats[vertex] - point.lat)).toBeLessThan(
          QUANTIZATION_DEG,
        );
      }
    }
  }
});

test("a one-ring polygon is closed and wound counterclockwise either way", () => {
  const clockwise = [[...square(-73.93, 40.72, 0.002)[0]].reverse()];
  const { features } = areaFeatures(
    decodePolygons(encoded([square(-73.93, 40.72, 0.002), clockwise])),
  );
  for (const { geometry } of features) {
    expect(geometry.type).toBe("Polygon");
    const [ring] = (geometry as GeoPolygon).coordinates;
    expect(ring.length).toBe(5);
    expect(ring[0]).toEqual(ring[4]);
    expect(signedArea(ring)).toBeGreaterThan(0);
  }
});

test("an inner ring becomes a clockwise hole in its outer ring", () => {
  const { features } = areaFeatures(decodePolygons(encoded([HOLED])));
  expect(features.length).toBe(1);
  const { coordinates } = features[0].geometry as MultiPolygon;
  expect(coordinates.length).toBe(1);
  const [outer, hole] = coordinates[0];
  expect(signedArea(outer)).toBeCloseTo(0.004 ** 2, 9);
  expect(signedArea(hole)).toBeCloseTo(-(0.001 ** 2), 9);
});

test("two separate rings stay two outer rings", () => {
  const twoParts: Polygon = [
    ...square(-73.93, 40.72, 0.001),
    ...square(-73.92, 40.72, 0.001),
  ];
  const { features } = areaFeatures(decodePolygons(encoded([twoParts])));
  const { coordinates } = features[0].geometry as MultiPolygon;
  expect(coordinates.length).toBe(2);
  for (const [outer] of coordinates) {
    expect(signedArea(outer)).toBeGreaterThan(0);
  }
});

test("abutting lots are filled without antialiased edges", () => {
  for (const theme of ["light", "dark"] as const) {
    const layer = industrialLayer(theme);
    expect(layer.type === "fill" && layer.paint?.["fill-antialias"]).toBe(
      false,
    );
  }
});

test("historic districts are a fill and an outline over one source", () => {
  const layers = historicLayers("light");
  expect(layers.map((layer) => layer.type)).toEqual(["fill", "line"]);
  expect(
    new Set(layers.map((layer) => ("source" in layer ? layer.source : null))),
  ).toEqual(new Set(["historic"]));
});
