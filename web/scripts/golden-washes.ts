// Writes shared/fixtures/<wash>/: wash tiles drawn by the web's own tile code in Chrome, with the
// data files they were drawn from, for the Rust core's washes to match.
// `bun run golden-washes [wash...]` (every wash when none is named); needs the data under PUBLIC
// (default web/public), Chrome and Playwright, so CI never runs it. PLAYWRIGHT names the playwright
// package when it isn't installed here, CHROME the browser binary.

import { mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { TREE_COVER_COLOR } from "../src/overlays/colors";
import { pollenLevels, pollenTable, slotColors } from "../src/pollen/calendar";
import { seasonsFor } from "../src/pollen/feed";
import type { ThemeName } from "../src/theme/palette";
import type {
  GenusParams,
  TileCoords,
  TileParams,
  VectorTileParams,
  WalksParams,
} from "../src/tiles/protocol";
import { FIXTURES_DIR, stableJson } from "./shared-json";

const PUBLIC = process.env.PUBLIC ?? join(import.meta.dirname, "../public");
const ORIGIN = "https://golden.invalid";
const CHROME =
  process.env.CHROME ??
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";

/** The params of a tile the worker draws as an image. */
export type WashParams = Exclude<TileParams, VectorTileParams | WalksParams>;

/** One tile of a wash's fixture; ratio 2 is the web's capped device pixel ratio (src/tiles/raster.ts). */
export interface WashTile extends TileCoords {
  region: string;
  ratio: number;
  // Params laid over the wash's for this tile, whose name ends the file's.
  variant?: { name: string; params: Partial<GenusParams> };
}

/** A wash's fixture: drawn by the renderer its params' kind names (./golden-washes-page.ts). */
export interface Wash {
  name: string;
  params: WashParams;
  tiles: readonly WashTile[];
  themes: readonly ThemeName[];
}

/** The pollen params a region's layer draws on `day` from the typical seasons, all switched on. */
function pollenParams(
  region: string,
  day: number,
  wind: { fromDeg: number; speed: number } | null,
): WashParams {
  const table = pollenTable(region);
  if (!table) {
    throw new Error(`${region} has no pollen table`);
  }
  const { levels, layers } = pollenLevels(
    table,
    seasonsFor(null, 0),
    day,
    new Set(),
  );
  return {
    kind: "pollen",
    url: "tiles/pollen-field/{layer}/{z}/{x}/{y}.webp",
    maxNativeZoom: 14,
    levels,
    colors: slotColors(table),
    layers,
    wind,
  };
}

const PLAIN: WashTile["variant"] = { name: "plain", params: { plain: true } };

/** Every wash with a fixture; a new wash is one more entry. */
export const WASHES: readonly Wash[] = [
  {
    name: "canopy",
    params: {
      kind: "canopy",
      url: "tiles/canopy/{z}/{x}/{y}.webp",
      maxNativeZoom: 15,
    },
    // Native tiles in each region and one magnified past the finest baked level; the 256 px ones
    // keep the fixtures small.
    tiles: [
      { region: "nyc", z: 15, x: 9651, y: 12311, ratio: 2 },
      { region: "nyc", z: 17, x: 38605, y: 49247, ratio: 2 },
      { region: "sf", z: 14, x: 2617, y: 6333, ratio: 1 },
      { region: "stl", z: 13, x: 2041, y: 3141, ratio: 1 },
    ],
    themes: ["light", "dark"],
  },
  {
    // March 21: elm, maple and the other wind-pollinated in flower, two of the four layers; a
    // west-southwest wind at 0.75 of the tail's weight leans it from z12 up.
    name: "pollen",
    params: pollenParams("nyc", 80, { fromDeg: 250, speed: 4 }),
    tiles: [
      { region: "nyc", z: 12, x: 1206, y: 1539, ratio: 1 },
      { region: "nyc", z: 16, x: 19302, y: 24622, ratio: 2 },
    ],
    themes: ["light", "dark"],
  },
  {
    // The same day in calm air, with no tail below z12 and none past it either.
    name: "pollen-calm",
    params: pollenParams("stl", 80, null),
    tiles: [
      { region: "stl", z: 11, x: 510, y: 785, ratio: 1 },
      { region: "stl", z: 13, x: 2043, y: 3141, ratio: 1 },
    ],
    themes: ["light", "dark"],
  },
  {
    name: "tree-cover-nyc",
    params: {
      kind: "tree-cover",
      url: "tiles/tree-cover/nyc/{z}/{x}/{y}.webp",
      maxNativeZoom: 13,
      color: TREE_COVER_COLOR,
    },
    tiles: [
      { region: "nyc", z: 11, x: 603, y: 769, ratio: 1 },
      { region: "nyc", z: 15, x: 9651, y: 12311, ratio: 2 },
    ],
    themes: ["light", "dark"],
  },
  {
    name: "tree-cover-sf",
    params: {
      kind: "tree-cover",
      url: "tiles/tree-cover/sf/{z}/{x}/{y}.webp",
      maxNativeZoom: 13,
      color: TREE_COVER_COLOR,
    },
    tiles: [{ region: "sf", z: 13, x: 1309, y: 3166, ratio: 2 }],
    themes: ["light", "dark"],
  },
  {
    name: "genus",
    params: {
      kind: "genus",
      url: "tiles/genus-field/{layer}/{z}/{x}/{y}.webp",
      canopyUrl: "tiles/canopy/{z}/{x}/{y}.webp",
      maxNativeZoom: 14,
      canopyMaxNativeZoom: 15,
      enabled: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
      plain: false,
    },
    // A level-12 tile with no sidewalks, one with them, and one magnified past both pyramids at
    // ratio 2; the street chunks under the last two are small ones, to keep the fixture small.
    tiles: [
      { region: "nyc", z: 12, x: 1203, y: 1542, ratio: 1 },
      { region: "stl", z: 15, x: 8170, y: 12557, ratio: 1 },
      { region: "sf", z: 17, x: 21073, y: 50673, ratio: 2 },
      // The key folded, with sidewalks and without.
      { region: "nyc", z: 12, x: 1203, y: 1542, ratio: 1, variant: PLAIN },
      { region: "stl", z: 15, x: 8170, y: 12557, ratio: 1, variant: PLAIN },
    ],
    themes: ["light", "dark"],
  },
  {
    // Brooklyn shopping streets inside one small street chunk, so no neighbor is read: a tile at
    // ratio 1, and one at ratio 2 where the blur is near its 5 px cap.
    name: "commercial",
    params: { kind: "commercial" },
    tiles: [
      { region: "nyc", z: 14, x: 4822, y: 6165, ratio: 1 },
      { region: "nyc", z: 16, x: 19291, y: 24661, ratio: 2 },
    ],
    themes: ["light", "dark"],
  },
];

// Declared locally: @types/bun's globals clash with the DOM lib (as in ./build-sw.ts).
declare const Bun: {
  build(options: {
    entrypoints: string[];
    target: "browser";
    define: Record<string, string>;
  }): Promise<{
    success: boolean;
    logs: unknown[];
    outputs: { text(): Promise<string> }[];
  }>;
};

interface Route {
  request(): { url(): string };
  fulfill(response: {
    status: number;
    contentType?: string;
    body?: string | Buffer;
  }): Promise<void>;
}

interface Page {
  route(pattern: string, handler: (route: Route) => unknown): Promise<void>;
  goto(url: string): Promise<unknown>;
  waitForFunction(expression: string): Promise<unknown>;
  evaluate<Result, Argument>(
    run: (argument: Argument) => Result | Promise<Result>,
    argument: Argument,
  ): Promise<Result>;
  close(): Promise<void>;
}

type RenderArgs = [
  wash: string,
  params: WashParams,
  coords: TileCoords,
  theme: ThemeName,
  ratio: number,
];

type RenderWash = (...args: RenderArgs) => Promise<number[] | null>;

const CONTENT_TYPES: Record<string, string> = {
  webp: "image/webp",
  png: "image/png",
  json: "application/json",
  bin: "application/octet-stream",
};

function contentType(path: string): string {
  return (
    CONTENT_TYPES[path.slice(path.lastIndexOf(".") + 1)] ??
    "application/octet-stream"
  );
}

async function readOptional(path: string): Promise<Buffer | null> {
  try {
    return await readFile(path);
  } catch {
    return null;
  }
}

async function bundlePage(): Promise<string> {
  const built = await Bun.build({
    entrypoints: [join(import.meta.dirname, "golden-washes-page.ts")],
    target: "browser",
    define: {
      "process.env.DATA_BASE": "undefined",
      "process.env.DATA_UNITS": "undefined",
    },
  });
  if (!built.success) {
    throw new AggregateError(built.logs, "the page bundle failed");
  }
  return await built.outputs[0].text();
}

/**
 * Opens a fresh page, so no cache carries a file over from another tile, serving the page and
 * every data file under PUBLIC; `read` collects the data paths it served.
 */
async function openPage(
  browser: { newPage(): Promise<Page> },
  script: string,
  read: Map<string, Buffer>,
): Promise<Page> {
  const page = await browser.newPage();
  await page.route(`${ORIGIN}/**`, async (route) => {
    const path = decodeURIComponent(
      new URL(route.request().url()).pathname.slice(1),
    );
    if (path === "index.html") {
      return route.fulfill({
        status: 200,
        contentType: "text/html",
        body: `<!doctype html><script type="module">${script}</script>`,
      });
    }
    const bytes = await readOptional(join(PUBLIC, path));
    if (bytes === null) {
      return route.fulfill({ status: 404 });
    }
    read.set(path, bytes);
    return route.fulfill({
      status: 200,
      contentType: contentType(path),
      body: bytes,
    });
  });
  await page.goto(`${ORIGIN}/index.html`);
  await page.waitForFunction("typeof globalThis.renderWash === 'function'");
  return page;
}

async function writeWash(
  browser: { newPage(): Promise<Page> },
  script: string,
  wash: Wash,
): Promise<void> {
  const out = join(FIXTURES_DIR, wash.name);
  await rm(out, { recursive: true, force: true });
  const tiles: (WashTile & { sources: string[] })[] = [];
  for (const tile of wash.tiles) {
    const { z, x, y, ratio, variant } = tile;
    const params = { ...wash.params, ...variant?.params } as WashParams;
    const name = [z, x, y, ...(variant ? [variant.name] : [])].join("-");
    const read = new Map<string, Buffer>();
    const page = await openPage(browser, script, read);
    try {
      for (const theme of wash.themes) {
        const png = await page.evaluate(
          (args: RenderArgs) =>
            (globalThis as unknown as { renderWash: RenderWash }).renderWash(
              ...args,
            ),
          [wash.name, params, { z, x, y }, theme, ratio] as RenderArgs,
        );
        if (png === null) {
          throw new Error(`${wash.name} ${name} has nothing to draw`);
        }
        const path = join(out, theme, `${name}.png`);
        await mkdir(dirname(path), { recursive: true });
        await writeFile(path, new Uint8Array(png));
        console.log(`wrote ${path}`);
      }
    } finally {
      await page.close();
    }
    for (const [path, bytes] of read) {
      await mkdir(dirname(join(out, "sources", path)), { recursive: true });
      await writeFile(join(out, "sources", path), bytes);
    }
    tiles.push({ ...tile, sources: [...read.keys()].sort() });
  }
  await writeFile(
    join(out, "tiles.json"),
    stableJson({ params: wash.params, themes: wash.themes, tiles }),
  );
}

async function main(names: string[]): Promise<void> {
  const unknown = names.filter(
    (name) => !WASHES.some((wash) => wash.name === name),
  );
  if (unknown.length > 0) {
    throw new Error(`no such wash: ${unknown.join(", ")}`);
  }
  const chosen =
    names.length === 0
      ? WASHES
      : WASHES.filter((wash) => names.includes(wash.name));
  const script = await bundlePage();
  const { chromium } = await import(process.env.PLAYWRIGHT ?? "playwright");
  const browser = await chromium.launch({
    executablePath: CHROME,
    args: ["--use-angle=metal", "--use-gl=angle"],
  });
  try {
    for (const wash of chosen) {
      await writeWash(browser, script, wash);
    }
  } finally {
    await browser.close();
  }
}

if (import.meta.main) {
  await main(process.argv.slice(2));
}
