// Hashes public/ into its units (src/data/units.ts) and writes .build/data-units.json.
// A unit's hash names its files' paths and bytes together, so its bucket prefix never changes meaning.

import { createHash } from "node:crypto";
import { mkdir, readdir, readFile, writeFile } from "node:fs/promises";
import { dirname, join, relative } from "node:path";
import { isFeedPath, unitOf } from "../src/data/units.ts";
import { pooled } from "./r2.ts";

const ROOT = join(import.meta.dirname, "..");
export const PUBLIC_DIR = process.env.PUBLIC ?? join(ROOT, "public");
export const DATA_UNITS_PATH = join(ROOT, ".build", "data-units.json");

export interface UnitEntry {
  hash: string;
  files: number;
  bytes: number;
}

export interface DataUnits {
  deploy: Record<string, UnitEntry>;
  feeds: Record<string, UnitEntry>;
}

/** The tiler's stamps, and the shed gate's record of what the file was placed against. */
export function skipped(path: string): boolean {
  return (
    path.split("/").some((segment) => segment.startsWith(".")) ||
    /^sheds\/[^/]+\/inputs\.json$/.test(path)
  );
}

/** Every data file under `root`, relative and sorted, the tiler's stamps left out. */
export async function dataFiles(root: string): Promise<string[]> {
  const entries = await readdir(root, { withFileTypes: true, recursive: true });
  return entries
    .filter((entry) => entry.isFile())
    .map((entry) =>
      relative(root, join(entry.parentPath, entry.name)).split("\\").join("/"),
    )
    .filter((path) => !skipped(path))
    .sort();
}

/** Units by name, each with its files sorted by path, as the hash reads them. */
export function groupUnits(paths: readonly string[]): Map<string, string[]> {
  const units = new Map<string, string[]>();
  for (const path of [...paths].sort()) {
    const unit = unitOf(path);
    const files = units.get(unit);
    if (files) {
      files.push(path);
    } else {
      units.set(unit, [path]);
    }
  }
  return units;
}

/** The first 64 bits of SHA-256 over each file's path, NUL, decimal length, NUL, then its bytes. */
export async function hashUnit(
  root: string,
  files: readonly string[],
): Promise<UnitEntry> {
  const hash = createHash("sha256");
  let bytes = 0;
  for (const path of files) {
    const content = await readFile(join(root, path));
    hash.update(`${path}\0${content.length}\0`);
    hash.update(content);
    bytes += content.length;
  }
  return { hash: hash.digest("hex").slice(0, 16), files: files.length, bytes };
}

// Units hash in parallel; within one the order is the hash's.
const HASH_LANES = 16;

/** Hash the data under `root` into deploy units and feed units. */
export async function hashData(
  root: string,
  only?: (path: string) => boolean,
): Promise<DataUnits> {
  const paths = (await dataFiles(root)).filter((path) => only?.(path) ?? true);
  const units = groupUnits(paths);
  const entries = new Map<string, UnitEntry>();
  await pooled([...units.keys()], HASH_LANES, async (unit) => {
    entries.set(unit, await hashUnit(root, units.get(unit) ?? []));
  });
  const deploy: Record<string, UnitEntry> = {};
  const feeds: Record<string, UnitEntry> = {};
  for (const unit of [...entries.keys()].sort()) {
    const entry = entries.get(unit);
    if (entry) {
      (isFeedPath(unit) ? feeds : deploy)[unit] = entry;
    }
  }
  return { deploy, feeds };
}

/** Read `.build/data-units.json`, which `bun run data-units` writes. */
export async function readDataUnits(
  path: string = DATA_UNITS_PATH,
): Promise<DataUnits> {
  return JSON.parse(await readFile(path, "utf-8")) as DataUnits;
}

/** Unit to hash alone, the shape the shell bakes in. */
export function hashesOf(
  entries: Readonly<Record<string, UnitEntry>>,
): Record<string, string> {
  return Object.fromEntries(
    Object.entries(entries).map(([unit, { hash }]) => [unit, hash]),
  );
}

if (import.meta.main) {
  const started = performance.now();
  const units = await hashData(PUBLIC_DIR);
  await mkdir(dirname(DATA_UNITS_PATH), { recursive: true });
  await writeFile(DATA_UNITS_PATH, `${JSON.stringify(units, null, 1)}\n`);
  const all = [...Object.values(units.deploy), ...Object.values(units.feeds)];
  const files = all.reduce((total, entry) => total + entry.files, 0);
  const bytes = all.reduce((total, entry) => total + entry.bytes, 0);
  console.log(
    `data-units: ${Object.keys(units.deploy).length} deploy units and ${Object.keys(units.feeds).length} feed units,` +
      ` ${files.toLocaleString()} files, ${(bytes / 1e6).toFixed(0)} MB, in ${((performance.now() - started) / 1000).toFixed(1)} s`,
  );
}
