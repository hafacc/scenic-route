// The feeds (src/data/units.ts FEED_DIRS) between public/ and the bucket's pointer.
//   pull [--refresh] [folders…]    download the pointer's files into public/; no key needed
//   publish [--prune] <folders…>   upload what changed and move the pointer; CI only
// The bucket keeps each feed's current version and the one before it.

import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { FEED_DIRS } from "../src/data/units";
import { DATA_UNITS_PATH, dataFiles, hashData, PUBLIC_DIR } from "./data-units";
import {
  deleteKeys,
  getJson,
  listPrefix,
  PUBLIC_BASE,
  putJsonIfMatch,
  putObject,
  r2Client,
  type S3Like,
} from "./r2";
import type { Manifest, Marker } from "./r2-deploy";

export const POINTER_KEY = "live/feeds.json";
/** Where pull-feeds records the version of each unit it pulled. */
export const PULLED_FEEDS_PATH = join(
  dirname(DATA_UNITS_PATH),
  "pulled-feeds.json",
);
/** Where update-sheds records the graph hash each shed unit was placed on. */
export const PLACED_ON_PATH = join(dirname(DATA_UNITS_PATH), "placed-on.json");

// `files` lets `pull` fetch a unit's files without a listing, which needs the write key.
export interface Pointer {
  feeds: Record<string, string>;
  previous: Record<string, string>;
  files: Record<string, string[]>;
}

const EMPTY: Pointer = { feeds: {}, previous: {}, files: {} };
const ATTEMPTS = 3;

function inFolders(folders: readonly string[]): (path: string) => boolean {
  return (path) => folders.includes(path.split("/", 1)[0]);
}

function checkFolders(folders: readonly string[]): void {
  const unknown = folders.filter(
    (folder) => !(FEED_DIRS as readonly string[]).includes(folder),
  );
  if (unknown.length > 0) {
    throw new Error(
      `not feed folders: ${unknown.join(", ")} (they are ${FEED_DIRS.join(", ")})`,
    );
  }
}

export interface Published {
  changed: string[];
  dropped: string[];
}

/** A feed unit's version: its hash and the files under d/<hash>/. */
export interface FeedVersion {
  hash: string;
  files: string[];
}

/** A version the deploy staged, with the one its build pulled to start from. */
export interface StagedFeed extends FeedVersion {
  pulled?: string;
}

interface Moves {
  set: [string, FeedVersion][];
  pruned: string[];
}

// One conditional write moves every unit `plan` names, so a reader sees all of them or none.
async function movePointer(
  client: S3Like,
  plan: (pointer: Pointer) => Promise<Moves>,
  log: (line: string) => void,
): Promise<Published> {
  for (let attempt = 1; attempt <= ATTEMPTS; attempt += 1) {
    const read = await getJson<Pointer>(client, POINTER_KEY);
    const pointer: Pointer = { ...EMPTY, ...read?.value };
    const { set, pruned } = await plan(pointer);
    if (set.length === 0 && pruned.length === 0) {
      return { changed: [], dropped: [] };
    }
    const next: Pointer = {
      feeds: { ...pointer.feeds },
      previous: { ...pointer.previous },
      files: { ...pointer.files },
    };
    const doomed: string[] = [];
    for (const [unit, { hash, files }] of set) {
      retire(next, unit, doomed);
      next.feeds[unit] = hash;
      next.files[unit] = files;
      log(`  ${unit}: ${pointer.feeds[unit] ?? "new"} -> ${hash}`);
    }
    for (const unit of pruned) {
      retire(next, unit, doomed);
      delete next.feeds[unit];
      delete next.files[unit];
      log(`  ${unit}: pruned`);
    }
    if (await putJsonIfMatch(client, POINTER_KEY, next, read?.etag ?? null)) {
      // Deleted only once nothing the new pointer names can be one of them.
      const kept = new Set([
        ...Object.values(next.feeds),
        ...Object.values(next.previous),
      ]);
      const dropped = doomed.filter((hash) => !kept.has(hash));
      for (const hash of dropped) {
        await deleteKeys(
          client,
          (await listPrefix(client, `d/${hash}/`)).map(({ key }) => key),
        );
      }
      log(
        `feeds: ${set.length + pruned.length} units moved, ${dropped.length} old versions deleted`,
      );
      return { changed: [...set.map(([unit]) => unit), ...pruned], dropped };
    }
    log(`feeds: another job moved the pointer first; attempt ${attempt + 1}`);
  }
  throw new Error(`the pointer kept moving under ${ATTEMPTS} attempts`);
}

/** Upload the feed units in `folders` that differ from the pointer, then move the pointer to them. */
export async function publishFeeds(
  client: S3Like,
  root: string,
  folders: readonly string[],
  {
    prune = false,
    hold,
    log = console.log,
  }: {
    prune?: boolean;
    hold?: (unit: string) => Promise<string | null>;
    log?: (line: string) => void;
  } = {},
): Promise<Published> {
  checkFolders(folders);
  const local = (await hashData(root, inFolders(folders))).feeds;
  const paths = await dataFiles(root);
  const uploaded = new Set<string>();
  const published = await movePointer(
    client,
    async (pointer) => {
      const set: [string, FeedVersion][] = [];
      for (const [unit, { hash }] of Object.entries(local)) {
        if (pointer.feeds[unit] === hash) {
          continue;
        }
        // Asked on every attempt: a deploy that lands between attempts is what it guards against.
        const held = (await hold?.(unit)) ?? null;
        if (held !== null) {
          log(`  ${unit}: held back, ${held}`);
          continue;
        }
        const files = paths.filter((path) => unitFiles(path, unit));
        if (!uploaded.has(hash)) {
          await uploadFiles(client, root, hash, files);
          uploaded.add(hash);
        }
        set.push([unit, { hash, files }]);
      }
      // A job that failed to pull must not erase a feed, so only --prune removes one.
      const pruned = prune
        ? Object.keys(pointer.feeds).filter(
            (unit) => inFolders(folders)(unit) && !Object.hasOwn(local, unit),
          )
        : [];
      return { set, pruned };
    },
    log,
  );
  if (published.changed.length === 0) {
    log(`publish-feeds: ${folders.join(", ")} unchanged`);
  }
  return published;
}

/**
 * Why a shed unit must not be published, or null.
 *
 * Its file was placed on the graph `placedOn` names; once the bucket's newest deploy manifest names
 * another, that deploy re-placed the sheds and its publish job owns the pointer, so a file placed on
 * the old graph would overwrite the right one.
 */
export async function shedHold(
  client: S3Like,
  unit: string,
  placedOn: Readonly<Record<string, string>>,
): Promise<string | null> {
  const placed = placedOn[unit];
  if (placed === undefined) {
    return "no record of the graph it was placed on";
  }
  const newest = (await listPrefix(client, "manifests/"))
    .map(({ key }) => key)
    .sort()
    .at(-1);
  const manifest =
    newest === undefined ? null : await getJson<Manifest>(client, newest);
  const versionPath = `routing/${unit.split("/")[1]}.version.json`;
  const entry = manifest?.value.units[versionPath];
  if (entry === undefined) {
    return `the live deploy names no ${versionPath}`;
  }
  const version = await getJson<{ hash?: string }>(
    client,
    `d/${entry.hash}/${versionPath}`,
  );
  const live = version?.value.hash;
  return live === placed
    ? null
    : `placed on graph ${placed}, the live deploy serves ${live}; the deploy's re-place stands`;
}

/**
 * Upload one feed unit's files under its hash without moving the pointer; the deploy's re-placed
 * sheds. Marked done/ like a deploy unit, so the retention sweep removes it once nothing names it.
 */
export async function stageFeed(
  client: S3Like,
  root: string,
  unit: string,
  hash: string,
): Promise<FeedVersion> {
  const files = (await dataFiles(root)).filter((path) => unitFiles(path, unit));
  const bytes = await uploadFiles(client, root, hash, files);
  const marker: Marker = {
    unit,
    files: files.length,
    bytes,
    at: new Date().toISOString(),
  };
  await putObject(client, `done/${hash}`, JSON.stringify(marker));
  return { hash, files };
}

/** Point the feeds at versions already in the bucket, unless the pointer already names them. */
export async function moveFeeds(
  client: S3Like,
  versions: Readonly<Record<string, StagedFeed>>,
  log: (line: string) => void = console.log,
): Promise<Published> {
  return movePointer(
    client,
    async (pointer) => {
      const set = Object.entries(versions).filter(
        ([unit, { hash }]) => pointer.feeds[unit] !== hash,
      );
      for (const [unit, { pulled }] of set) {
        const live = pointer.feeds[unit];
        // The staged file is on the new graph; the job's next run on it catches the day up.
        if (pulled !== undefined && live !== pulled) {
          log(
            `::warning::${unit} was published as ${live} after this deploy pulled ${pulled};` +
              " the deploy's re-placed file replaces it, and the next daily run catches up",
          );
        }
      }
      return { set, pruned: [] };
    },
    log,
  );
}

// The current version becomes the previous one, and the previous one is doomed.
function retire(next: Pointer, unit: string, doomed: string[]): void {
  const current = next.feeds[unit];
  const previous = next.previous[unit];
  if (previous !== undefined && previous !== current) {
    doomed.push(previous);
  }
  if (current !== undefined) {
    next.previous[unit] = current;
  }
}

function unitFiles(path: string, unit: string): boolean {
  return path === unit || path.startsWith(`${unit}/`);
}

// Returns the bytes uploaded.
async function uploadFiles(
  client: S3Like,
  root: string,
  hash: string,
  files: readonly string[],
): Promise<number> {
  let bytes = 0;
  for (const path of files) {
    const body = await readFile(join(root, path));
    await putObject(client, `d/${hash}/${path}`, body);
    bytes += body.byteLength;
  }
  return bytes;
}

/**
 * Download the pointer's files in `folders` into `root` and record their versions; over the public
 * domain, so a laptop and the test job need no key.
 */
export async function pullFeeds(
  root: string,
  folders: readonly string[],
  refresh: boolean,
): Promise<void> {
  checkFolders(folders);
  const have = new Set(await dataFiles(root).catch(() => [] as string[]));
  const wanted = (pointer: Pointer): [string, string][] =>
    Object.entries(pointer.feeds)
      .filter(([unit]) => inFolders(folders)(unit))
      .flatMap(([unit, hash]) =>
        (pointer.files[unit] ?? [unit]).map((path): [string, string] => [
          path,
          hash,
        ]),
      );
  let pointer: Pointer;
  try {
    const response = await fetch(`${PUBLIC_BASE}${POINTER_KEY}`, {
      cache: "no-cache",
    });
    if (!response.ok) {
      throw new Error(`${response.status} ${response.statusText}`);
    }
    pointer = { ...EMPTY, ...((await response.json()) as Partial<Pointer>) };
  } catch (error) {
    const local = [...have].filter(inFolders(folders));
    // `--refresh` asks for the live copy, so a stale local one will not do.
    if (local.length > 0 && !refresh) {
      console.warn(
        `pull-feeds: could not read the pointer (${String(error)}); keeping the ${local.length} local files`,
      );
      return;
    }
    throw new Error(`pull-feeds: could not read the pointer: ${String(error)}`);
  }
  let fetched = 0;
  for (const [path, hash] of wanted(pointer)) {
    if (!refresh && have.has(path)) {
      continue;
    }
    const url = `${PUBLIC_BASE}d/${hash}/${path}`;
    const response = await fetch(url);
    if (!response.ok) {
      throw new Error(`${url}: ${response.status} ${response.statusText}`);
    }
    const target = join(root, path);
    await mkdir(dirname(target), { recursive: true });
    await writeFile(target, new Uint8Array(await response.arrayBuffer()));
    fetched += 1;
  }
  const pulled = JSON.parse(
    (await readFile(PULLED_FEEDS_PATH, "utf-8").catch(() => null)) ?? "{}",
  ) as Record<string, string>;
  for (const [unit, hash] of Object.entries(pointer.feeds)) {
    if (inFolders(folders)(unit)) {
      pulled[unit] = hash;
    }
  }
  await mkdir(dirname(PULLED_FEEDS_PATH), { recursive: true });
  await writeFile(PULLED_FEEDS_PATH, `${JSON.stringify(pulled)}\n`);
  console.log(`pull-feeds: ${fetched} files fetched into ${root}`);
}

if (import.meta.main) {
  const [command, ...rest] = process.argv.slice(2);
  const folders = rest.filter((word) => !word.startsWith("--"));
  if (command === "pull") {
    await pullFeeds(
      PUBLIC_DIR,
      folders.length > 0 ? folders : [...FEED_DIRS],
      rest.includes("--refresh"),
    );
  } else if (command === "publish" && folders.length > 0) {
    const client = r2Client();
    const placedOn = JSON.parse(
      (await readFile(PLACED_ON_PATH, "utf-8").catch(() => null)) ?? "{}",
    ) as Record<string, string>;
    await publishFeeds(client, PUBLIC_DIR, folders, {
      prune: rest.includes("--prune"),
      hold: async (unit) =>
        unit.startsWith("sheds/") ? shedHold(client, unit, placedOn) : null,
    });
  } else {
    throw new Error(
      "usage: feeds.ts pull [--refresh] [folders…] | publish [--prune] <folders…>",
    );
  }
}
