import { expect, test } from "bun:test";
import { VectorTile } from "@mapbox/vector-tile";
import { PbfReader } from "pbf";
import { STREET_SCORE_SOURCE_LAYER } from "../map/street-score";
import { TREE_DOTS_SOURCE_LAYER } from "../map/tree-dots";
import { pxAtZ0 } from "../map/zoom";
import type { StreetSegment } from "../streets/chunk";
import { unproject } from "./mercator";
import { streetScoreEncoder } from "./street-score";
import { treeDotsEncoder } from "./tree-dots";
import { encodeVectorTile, tileUnits, VECTOR_EXTENT } from "./vector-tile";

function decode(bytes: Uint8Array): VectorTile {
  return new VectorTile(new PbfReader(bytes));
}

function points(
  tile: VectorTile,
  layer: string,
  index: number,
): [number, number][] {
  return tile.layers[layer]
    .feature(index)
    .loadGeometry()
    .flat()
    .map(({ x, y }) => [x, y]);
}

test("points and lines survive an encode and decode with their tags", () => {
  const tile = decode(
    encodeVectorTile({
      dots: [
        {
          type: "point",
          point: [10, 20],
          tags: { genus: 3, "radius-z0": 0.25 },
        },
      ],
      lines: [
        {
          type: "line",
          line: [
            [0, 0],
            [VECTOR_EXTENT, 5],
            [-40, VECTOR_EXTENT + 40],
          ],
          tags: { level: 7, side: -1 },
        },
      ],
    }),
  );
  expect(tile.layers.dots.extent).toBe(VECTOR_EXTENT);
  expect(tile.layers.dots.length).toBe(1);
  expect(tile.layers.dots.feature(0).type).toBe(1);
  expect(tile.layers.dots.feature(0).properties).toEqual({
    genus: 3,
    "radius-z0": 0.25,
  });
  expect(points(tile, "dots", 0)).toEqual([[10, 20]]);
  expect(tile.layers.lines.feature(0).type).toBe(2);
  expect(tile.layers.lines.feature(0).properties).toEqual({
    level: 7,
    side: -1,
  });
  expect(points(tile, "lines", 0)).toEqual([
    [0, 0],
    [VECTOR_EXTENT, 5],
    [-40, VECTOR_EXTENT + 40],
  ]);
});

test("a tile's corners map to its units", () => {
  const coords = { x: 4824, y: 6156, z: 14 };
  const northWest = unproject(coords.x * 256, coords.y * 256, coords.z);
  const southEast = unproject((coords.x + 1) * 256, (coords.y + 1) * 256, 14);
  expect(tileUnits(coords, northWest.lng, northWest.lat)).toEqual([0, 0]);
  expect(tileUnits(coords, southEast.lng, southEast.lat)).toEqual([
    VECTOR_EXTENT,
    VECTOR_EXTENT,
  ]);
});

test("a tree tile holds only the trees inside it, with genus and crown", () => {
  const coords = { x: 4824, y: 6156, z: 14 };
  const inside = unproject(coords.x * 256 + 64, coords.y * 256 + 128, 14);
  const outside = unproject(coords.x * 256 - 1, coords.y * 256 + 128, 14);
  const cell = (lng: number, lat: number): string =>
    `${Math.floor(lng / 0.004)},${Math.floor(lat / 0.004)}`;
  const buckets = new Map<string, number[]>();
  for (const [tree, { lng, lat }] of [inside, outside].entries()) {
    const key = cell(lng, lat);
    buckets.set(key, [...(buckets.get(key) ?? []), tree]);
  }
  const trees = {
    lngs: Float64Array.from([inside.lng, outside.lng]),
    lats: Float64Array.from([inside.lat, outside.lat]),
    crownM: Float32Array.from([4, 4]),
    genus: Uint8Array.from([5, 6]),
    buckets,
  };
  const tile = decode(
    treeDotsEncoder.encode(trees, coords, { kind: "tree-dots", file: "" }),
  );
  const layer = tile.layers[TREE_DOTS_SOURCE_LAYER];
  expect(layer.length).toBe(1);
  expect(layer.feature(0).properties.genus).toBe(5);
  const center = unproject((coords.x + 0.5) * 256, (coords.y + 0.5) * 256, 14);
  expect(layer.feature(0).properties["radius-z0"]).toBeCloseTo(
    pxAtZ0(4, center.lat),
    12,
  );
  expect(points(tile, TREE_DOTS_SOURCE_LAYER, 0)).toEqual([
    [VECTOR_EXTENT / 4, VECTOR_EXTENT / 2],
  ]);
});

test("street score cuts each side into runs of one level and skips stranded segments", () => {
  const coords = { x: 1205, y: 1539, z: 12 };
  const along = [0.2, 0.4, 0.6, 0.8].map((fraction) =>
    unproject((coords.x + fraction) * 256, (coords.y + 0.5) * 256, 12),
  );
  const sidewalk: StreetSegment = {
    lngs: Float64Array.from(along, ({ lng }) => lng),
    lats: Float64Array.from(along, ({ lat }) => lat),
    // Left: 80, 80, 200, 200 (levels 10, 17, 25); right: all zero, so nothing is drawn.
    densities: Uint8Array.from([80, 0, 80, 0, 200, 0, 200, 0]),
    offsetMeters: 6,
    stranded: false,
  };
  const path: StreetSegment = {
    ...sidewalk,
    densities: Uint8Array.from([64, 64, 64, 64, 64, 64, 64, 64]),
    offsetMeters: 0,
  };
  const dropped: StreetSegment = { ...sidewalk, stranded: true };
  const tile = decode(
    streetScoreEncoder.encode([sidewalk, path, dropped], coords, {
      kind: "street-score",
    }),
  );
  const layer = tile.layers[STREET_SCORE_SOURCE_LAYER];
  const features = Array.from({ length: layer.length }, (_unused, index) => {
    const { level, side } = layer.feature(index).properties;
    const offset = layer.feature(index).properties["offset-z0"];
    const vertices = points(tile, STREET_SCORE_SOURCE_LAYER, index).length;
    return { level, side, offset, vertices };
  });
  expect(
    features.map(({ level, side, vertices }) => ({ level, side, vertices })),
  ).toEqual([
    { level: 10, side: -1, vertices: 2 },
    { level: 17, side: -1, vertices: 2 },
    { level: 25, side: -1, vertices: 2 },
    { level: 8, side: 0, vertices: 4 },
  ]);
  expect(features[3].offset).toBe(0);
  expect(features[0].offset).toBeGreaterThan(0);
});
