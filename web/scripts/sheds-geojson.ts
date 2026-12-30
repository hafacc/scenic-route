// Writes the web's scaffolding GeoJSON for one city and day, as shed-layer.svelte hands it to the
// map, so the Rust core's crates/core/tests/sheds.rs can be checked against it by hand:
// `bun build scripts/sheds-geojson.ts --target=node --outfile=<tool.mjs>`, then
// `node <tool.mjs> <city> <YYYY-MM-DD> <out.json>`, reading the graph and the shed
// file under PUBLIC (web/public, say). Run under Node, as Chrome's math is what the core
// matches; Bun's cosine and hypot round differently, enough to move a span end on or off a node.

import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { CITIES, setActiveCity } from "../src/cities";
import { decodeGraph } from "../src/routing/graph";
import { decodeSheds, SHED_EPOCH_DAY, shedsOn } from "../src/routing/sheds";
import { strokesGeoJson } from "../src/tiles/path-strokes";
import { strokesOf } from "../src/tiles/shed-strokes";

const PUBLIC = process.env.PUBLIC ?? "";
const MILLISECONDS_PER_DAY = 86_400_000;

async function main(cityId: string, date: string, out: string): Promise<void> {
  const city = CITIES.find(({ id }) => id === cityId);
  if (!city) {
    throw new Error(`no city ${cityId}`);
  }
  setActiveCity(city);
  const [bytes, version, text] = await Promise.all([
    readFile(join(PUBLIC, `routing/${cityId}.bin`)),
    readFile(join(PUBLIC, `routing/${cityId}.version.json`), "utf8"),
    readFile(join(PUBLIC, `sheds/${cityId}/sheds.tsv`), "utf8"),
  ]);
  const graph = decodeGraph(
    bytes.buffer.slice(
      bytes.byteOffset,
      bytes.byteOffset + bytes.byteLength,
    ) as ArrayBuffer,
    JSON.parse(version),
  );
  // The shed day of a calendar date, as shedDay reads one in the city's zone.
  const day = Math.round(
    (Date.parse(date) - Date.parse(SHED_EPOCH_DAY)) / MILLISECONDS_PER_DAY,
  );
  const history = decodeSheds(text);
  const geojson = strokesGeoJson(
    strokesOf(graph, shedsOn(graph, history, day)),
  );
  await writeFile(out, JSON.stringify(geojson));
  console.log(`${geojson.features.length} features on day ${day} to ${out}`);
}

if (process.argv[1]?.includes("sheds-geojson")) {
  const [cityId, date, out] = process.argv.slice(2);
  if (!cityId || !date || !out || !PUBLIC) {
    throw new Error(
      "usage: PUBLIC=<dir> node <tool.mjs> <city> <YYYY-MM-DD> <out.json>",
    );
  }
  await main(cityId, date, out);
}
