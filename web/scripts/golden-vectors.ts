// Writes shared/fixtures/vectors/: vector tiles the web encodes on the device (tree dots, tree
// cover), for the Rust core's encoders to match byte for byte.
// `bun run golden-vectors [source...]` (every source when none is named); needs the data under
// PUBLIC (default web/public), so CI never runs it. Each tile records its output's and its data
// files' SHA-256; a tile marked `kept` also keeps its data files in the fixture, the rest are
// checked by crates/ffi only where the same data is on disk. DUMP names a folder to write the
// tiles themselves into, for comparing by hand.

import { createHash } from "node:crypto";
import { mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { cityById, setActiveCity } from "../src/cities";
import { setDataBase } from "../src/data/url";
import {
  STROKE_HANDOFF_ZOOM,
  STROKES_LEVEL,
  STROKES_SOURCE_LAYER,
  strokeReach,
} from "../src/map/strokes";
import { decodeCanopyRuns } from "../src/routing/canopy-runs";
import { decodeGraph } from "../src/routing/graph";
import { canopyStrokes } from "../src/tiles/canopy-strokes";
import type { TileCoords } from "../src/tiles/protocol";
import StrokeTiles from "../src/tiles/stroke-grid";
import { treeDotsEncoder } from "../src/tiles/tree-dots";
import manifest from "../src/tree-cover/manifest.json";
import { FIXTURES_DIR, stableJson } from "./shared-json";

const PUBLIC = process.env.PUBLIC ?? join(import.meta.dirname, "../public");
const OUT = join(FIXTURES_DIR, "vectors");

type Source = "tree-dots" | "tree-cover";

/** One tile of a source's fixture; `kept` keeps its data files in the fixture, for CI. */
interface VectorTile extends TileCoords {
  source: Source;
  region: string;
  kept?: boolean;
}

/** Every tile checked; a new one is one more entry. */
const TILES: readonly VectorTile[] = [
  { source: "tree-dots", region: "nyc", z: 13, x: 2412, y: 3078 },
  { source: "tree-dots", region: "sf", z: 13, x: 1310, y: 3166 },
  { source: "tree-dots", region: "stl", z: 13, x: 2042, y: 3141 },
  { source: "tree-cover", region: "nyc", z: 12, x: 1206, y: 1539 },
  { source: "tree-cover", region: "nyc", z: 12, x: 1207, y: 1540 },
  { source: "tree-cover", region: "sf", z: 12, x: 655, y: 1583 },
  { source: "tree-cover", region: "stl", z: 12, x: 1021, y: 1570 },
];

function sha256(bytes: Uint8Array): string {
  return createHash("sha256").update(bytes).digest("hex");
}

async function readOptional(path: string): Promise<Buffer | null> {
  try {
    return await readFile(path);
  } catch {
    return null;
  }
}

// Declared locally: @types/bun's globals clash with the DOM lib (as in ./build-sw.ts).
declare const Bun: {
  serve(options: {
    port: number;
    fetch(request: Request): Promise<Response>;
  }): { port: number; stop(): void };
};

// Serves PUBLIC as the data root, a missing file a 404, as the deploy does.
function serve(): { stop(): void } {
  const server = Bun.serve({
    port: 0,
    async fetch(request) {
      const path = decodeURIComponent(new URL(request.url).pathname.slice(1));
      const bytes = await readOptional(join(PUBLIC, path));
      return bytes === null
        ? new Response(null, { status: 404 })
        : new Response(new Uint8Array(bytes));
    },
  });
  setDataBase(`http://localhost:${server.port}/`);
  return server;
}

function cityOf(region: string): (typeof manifest.cities)[number] {
  const city = manifest.cities.find((entry) => entry.id === region);
  if (!city) {
    throw new Error(`no region ${region} in the manifest`);
  }
  return city;
}

// The data files a tile is made from, as the encoder reads them; missing ones are left out.
function inputsOf(tile: VectorTile): string[] {
  switch (tile.source) {
    case "tree-dots":
      return [`trees/${cityOf(tile.region).field.trees.file}`];
    case "tree-cover":
      return ["bin", "canopy.bin", "version.json"].map(
        (suffix) => `routing/${tile.region}.${suffix}`,
      );
  }
}

async function treeCoverTile(tile: VectorTile): Promise<Uint8Array> {
  // The stroke grid is sized at the active city's latitude.
  const city = cityById(tile.region);
  if (!city) {
    throw new Error(`no region ${tile.region}`);
  }
  setActiveCity(city);
  const read = async (suffix: string): Promise<Buffer> =>
    readFile(join(PUBLIC, `routing/${tile.region}.${suffix}`));
  const version = JSON.parse((await read("version.json")).toString()) as {
    hash?: string;
    keyHash?: string;
  };
  const graphBytes = await read("bin");
  const graph = decodeGraph(
    graphBytes.buffer.slice(
      graphBytes.byteOffset,
      graphBytes.byteOffset + graphBytes.byteLength,
    ) as ArrayBuffer,
    { hash: version.hash ?? "", keyHash: version.keyHash ?? "" },
  );
  const runBytes = await read("canopy.bin");
  const runs = decodeCanopyRuns(
    runBytes.buffer.slice(
      runBytes.byteOffset,
      runBytes.byteOffset + runBytes.byteLength,
    ) as ArrayBuffer,
  );
  const strokes = await canopyStrokes(graph, runs, async () => {});
  // As components/tree-cover-layer.svelte feeds the stroke tiles.
  const tiles = new StrokeTiles(
    STROKES_SOURCE_LAYER,
    strokeReach(STROKES_LEVEL, STROKE_HANDOFF_ZOOM),
    () => {},
  );
  tiles.setSource({
    prepare: (coords, reach) => strokes.prepare(coords, reach),
    strokes: (coords, reach) =>
      strokes.strokes(coords, reach).map((set) => ({ strokes: set, tags: {} })),
  });
  const bytes = await tiles.request(tile, new AbortController().signal);
  if (bytes === null) {
    throw new Error(`tree-cover ${tile.z}/${tile.x}/${tile.y} was not encoded`);
  }
  return bytes;
}

async function encode(tile: VectorTile): Promise<Uint8Array> {
  switch (tile.source) {
    case "tree-dots": {
      const params = {
        kind: "tree-dots",
        file: cityOf(tile.region).field.trees.file,
      } as const;
      return treeDotsEncoder.encode(
        await treeDotsEncoder.load(params, tile),
        tile,
        params,
      );
    }
    case "tree-cover":
      return treeCoverTile(tile);
  }
}

async function main(names: string[]): Promise<void> {
  // The stroke tiles cut between animation frames, which a script has none of.
  (globalThis as { requestAnimationFrame?: unknown }).requestAnimationFrame = (
    callback: (time: number) => void,
  ) => setTimeout(() => callback(performance.now()), 0);
  (globalThis as { cancelAnimationFrame?: unknown }).cancelAnimationFrame = (
    handle: number,
  ) => clearTimeout(handle);
  const server = serve();
  try {
    const chosen = TILES.filter(
      (tile) => names.length === 0 || names.includes(tile.source),
    );
    const index: unknown[] = [];
    if (names.length > 0) {
      // Keep the other sources' entries.
      const old = await readOptional(join(OUT, "tiles.json"));
      const kept =
        old === null ? [] : (JSON.parse(old.toString()) as VectorTile[]);
      index.push(...kept.filter((tile) => !names.includes(tile.source)));
      for (const source of names) {
        await rm(join(OUT, source), { recursive: true, force: true });
      }
    } else {
      await rm(OUT, { recursive: true, force: true });
    }
    for (const tile of chosen) {
      const { source, z, x, y } = tile;
      const bytes = await encode(tile);
      const inputs: Record<string, string> = {};
      for (const path of inputsOf(tile)) {
        const data = await readOptional(join(PUBLIC, path));
        if (data !== null) {
          inputs[path] = sha256(data);
          if (tile.kept) {
            await mkdir(dirname(join(OUT, source, "sources", path)), {
              recursive: true,
            });
            await writeFile(join(OUT, source, "sources", path), data);
          }
        }
      }
      if (process.env.DUMP) {
        const path = join(process.env.DUMP, `${source}-${z}-${x}-${y}.mvt`);
        await mkdir(dirname(path), { recursive: true });
        await writeFile(path, bytes);
      }
      index.push({
        ...tile,
        inputs,
        sha256: sha256(bytes),
        size: bytes.length,
      });
      console.log(`${source} ${z}/${x}/${y}: ${bytes.length} bytes`);
    }
    await mkdir(OUT, { recursive: true });
    await writeFile(join(OUT, "tiles.json"), stableJson(index));
  } finally {
    server.stop();
  }
}

if (import.meta.main) {
  await main(process.argv.slice(2));
}
