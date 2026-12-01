// Writes the GeoJSON the web hands MapLibre for every GeoJSON overlay in every region, and what each
// station bullet image shows, for the Rust core's to be checked against
// (crates/core/tests/overlay_features.rs).
// `bun run scripts/overlay-features.ts <out dir>`; reads the data under PUBLIC (default web/public).

import { existsSync } from "node:fs";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { areaFeatures, decodePolygons } from "../src/map/areas";
import { decodeFerries, ferryFeatures } from "../src/map/lines";
import { decodePoints, POINT_OVERLAYS, pointFeatures } from "../src/map/points";
import {
  bulletImageId,
  stationFeatures,
  stationMarkers,
} from "../src/map/stations";
import { subwayLineFeatures } from "../src/map/subway-lines";
import { letterColor, lineColor } from "../src/overlays/line-colors";
import { decodeSubway } from "../src/subway/format";
import manifest from "../src/tree-cover/manifest.json";

const PUBLIC = process.env.PUBLIC ?? join(import.meta.dirname, "../public");

/** Each GeoJSON source: the data file it reads and how the web turns that into features. */
const SOURCES: Record<
  string,
  { dir: string; features: (buffer: ArrayBuffer, region: string) => unknown }
> = {
  ...Object.fromEntries(
    POINT_OVERLAYS.map(({ id, dir, magic }) => [
      id,
      {
        dir,
        features: (buffer: ArrayBuffer) =>
          pointFeatures(decodePoints(buffer, magic)),
      },
    ]),
  ),
  subway: {
    dir: "subway",
    features: (buffer) => subwayLineFeatures(decodeSubway(buffer)),
  },
  "subway-stations": {
    dir: "subway",
    features: (buffer, region) =>
      stationFeatures(region, stationMarkers(decodeSubway(buffer))),
  },
  // Not a source: per bullet image, each route's text, shape and colors in both themes.
  "subway-bullets": {
    dir: "subway",
    features: (buffer, region) => {
      const { bullets, markers } = stationMarkers(decodeSubway(buffer));
      const images = new Map<string, unknown>();
      for (const { routes } of markers) {
        const id = bulletImageId(region, routes);
        if (routes.length > 0 && !images.has(id)) {
          images.set(
            id,
            routes.map((index) => {
              const bullet = bullets[index];
              const color = bullet?.color ?? "#334155";
              const named =
                bullet && bullet.text.length > 0 && bullet.text.length <= 2;
              return {
                diamond: bullet?.diamond ?? false,
                "fill-light": lineColor(color, "light"),
                "fill-dark": lineColor(color, "dark"),
                text: named ? bullet.text : null,
                "text-light": named
                  ? letterColor(bullet.color, bullet.textColor, "light")
                  : null,
                "text-dark": named
                  ? letterColor(bullet.color, bullet.textColor, "dark")
                  : null,
              };
            }),
          );
        }
      }
      return { features: [...images].map(([id, routes]) => ({ id, routes })) };
    },
  },
  ferries: {
    dir: "ferries",
    features: (buffer) => ferryFeatures(decodeFerries(buffer)),
  },
  historic: {
    dir: "historic",
    features: (buffer) => areaFeatures(decodePolygons(buffer)),
  },
};

const out = process.argv[2];
if (!out) {
  throw new Error("usage: bun run scripts/overlay-features.ts <out dir>");
}
await mkdir(out, { recursive: true });
for (const { id: region } of manifest.cities) {
  for (const [source, { dir, features }] of Object.entries(SOURCES)) {
    const path = join(PUBLIC, dir, `${region}.bin`);
    if (!existsSync(path)) {
      continue;
    }
    const file = await readFile(path);
    const buffer = file.buffer.slice(
      file.byteOffset,
      file.byteOffset + file.byteLength,
    ) as ArrayBuffer;
    const started = performance.now();
    const collection = features(buffer, region);
    const elapsed = performance.now() - started;
    await writeFile(
      join(out, `${source}-${region}.json`),
      JSON.stringify(collection),
    );
    const count = (collection as { features: unknown[] }).features.length;
    console.log(
      `${source} ${region}: ${count} features in ${elapsed.toFixed(0)} ms`,
    );
  }
}
