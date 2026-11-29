import { fetchData } from "../data/url";
import { TREE_DOTS_SOURCE_LAYER } from "../map/tree-dots";
import { pxAtZ0 } from "../map/zoom";
import { unproject } from "./mercator";
import type { TileCoords, TreeDotsParams } from "./protocol";
import type { TileEncoder } from "./renderer";
import { type Cursor, readVarint } from "./varint";
import {
  encodeVectorTile,
  type TileFeature,
  tileUnits,
  VECTOR_EXTENT,
} from "./vector-tile";

// The trees as vector tiles (src/map/tree-dots.ts draws them), each carrying its genus and crown.
const TREE_URL = "trees/{file}"; // relative to the page; layout: scripts/README.md
const TREE_FORMAT = 3;

const TILE_SIZE = 256;
const DECIMETERS_PER_METER = 10;

const CELL_DEG = 0.004; // ~440 m buckets

interface Trees {
  lngs: Float64Array;
  lats: Float64Array;
  crownM: Float32Array; // crown radius in meters, the dot's size
  genus: Uint8Array; // 0..12, the dot's color
  // Tree indices by `${floor(lng/CELL_DEG)},${floor(lat/CELL_DEG)}`.
  buckets: Map<string, number[]>;
}

// TREE v3 (crates/tiler/src/binfmt.rs): sorted varint deltas, then crown bytes, then genus bytes.
function decodeTrees(buffer: ArrayBuffer): Trees {
  const bytes = new Uint8Array(buffer);
  const view = new DataView(buffer);
  const magic = String.fromCharCode(bytes[0], bytes[1], bytes[2], bytes[3]);
  const version = view.getUint16(4, true);
  if (magic !== "TREE" || version !== TREE_FORMAT) {
    throw new Error(`not a v${TREE_FORMAT} tree blob`);
  }

  const count = view.getUint32(8, true);
  const originLng = view.getFloat64(16, true);
  const originLat = view.getFloat64(24, true);
  const scale = view.getFloat64(32, true);
  const cursor: Cursor = { offset: view.getUint16(6, true) };

  const lngs = new Float64Array(count);
  const lats = new Float64Array(count);
  let quantizedX = 0;
  let quantizedY = 0;
  for (let tree = 0; tree < count; tree++) {
    quantizedX += readVarint(bytes, cursor);
    quantizedY += readVarint(bytes, cursor);
    lngs[tree] = originLng + quantizedX * scale;
    lats[tree] = originLat + quantizedY * scale;
  }
  const crownM = new Float32Array(count);
  for (let tree = 0; tree < count; tree++) {
    crownM[tree] = bytes[cursor.offset] / DECIMETERS_PER_METER;
    cursor.offset += 1;
  }
  const genus = bytes.slice(cursor.offset, cursor.offset + count);

  const buckets = new Map<string, number[]>();
  for (let tree = 0; tree < count; tree++) {
    const key = `${Math.floor(lngs[tree] / CELL_DEG)},${Math.floor(lats[tree] / CELL_DEG)}`;
    const cell = buckets.get(key);
    if (cell) {
      cell.push(tree);
    } else {
      buckets.set(key, [tree]);
    }
  }
  return { lngs, lats, crownM, genus, buckets };
}

const loaded = new Map<string, Promise<Trees>>();

function loadTrees({ file }: TreeDotsParams): Promise<Trees> {
  const pending = loaded.get(file);
  if (pending) {
    return pending;
  } else {
    const url = TREE_URL.replace("{file}", file);
    const request = fetchData(url)
      .then(async (response) => {
        if (!response.ok) {
          throw new Error(`${url}: ${response.status} ${response.statusText}`);
        }
        return decodeTrees(await response.arrayBuffer());
      })
      .catch((error: unknown) => {
        loaded.delete(file);
        throw error;
      });
    loaded.set(file, request);
    return request;
  }
}

// One point per tree inside the tile; MapLibre draws each circle whole across the tile's edge.
function encode(trees: Trees, coords: TileCoords): Uint8Array {
  const originX = coords.x * TILE_SIZE;
  const originY = coords.y * TILE_SIZE;
  const northWest = unproject(originX, originY, coords.z);
  const southEast = unproject(
    originX + TILE_SIZE,
    originY + TILE_SIZE,
    coords.z,
  );
  const center = unproject(
    originX + TILE_SIZE / 2,
    originY + TILE_SIZE / 2,
    coords.z,
  );
  const radiusPerMeter = pxAtZ0(1, center.lat);
  const features: TileFeature[] = [];
  for (
    let cellX = Math.floor(northWest.lng / CELL_DEG);
    cellX <= Math.floor(southEast.lng / CELL_DEG);
    cellX++
  ) {
    for (
      let cellY = Math.floor(southEast.lat / CELL_DEG);
      cellY <= Math.floor(northWest.lat / CELL_DEG);
      cellY++
    ) {
      for (const tree of trees.buckets.get(`${cellX},${cellY}`) ?? []) {
        const point = tileUnits(coords, trees.lngs[tree], trees.lats[tree]);
        const [unitX, unitY] = point;
        if (
          unitX >= 0 &&
          unitX < VECTOR_EXTENT &&
          unitY >= 0 &&
          unitY < VECTOR_EXTENT
        ) {
          features.push({
            type: "point",
            point,
            tags: {
              genus: trees.genus[tree],
              "radius-z0": trees.crownM[tree] * radiusPerMeter,
            },
          });
        }
      }
    }
  }
  return encodeVectorTile({ [TREE_DOTS_SOURCE_LAYER]: features });
}

/** Encodes the street trees as vector tiles. */
export const treeDotsEncoder: TileEncoder<TreeDotsParams, Trees> = {
  load: loadTrees,
  encode,
};
