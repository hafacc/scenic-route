// The feeds (src/data/units.ts FEED_DIRS) between public/ and the bucket's pointer.
//   pull [--refresh] [folders…]    download the pointer's files into public/; no key needed
//   publish [--prune] <folders…>   upload what changed and move the pointer; CI only
// The bucket keeps each feed's current version and the one before it.

import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { FEED_DIRS } from "../src/data/units";
import { dataFiles, hashData, PUBLIC_DIR, type UnitEntry } from "./data-units";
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

export const POINTER_KEY = "live/feeds.json";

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

/** One conditional write moves every changed unit, so a reader sees all of them or none. */
export async function publishFeeds(
  client: S3Like,
  root: string,
  folders: readonly string[],
  {
    prune = false,
    log = console.log,
  }: { prune?: boolean; log?: (line: string) => void } = {},
): Promise<Published> {
  checkFolders(folders);
  const local = (await hashData(root, inFolders(folders))).feeds;
  const paths = await dataFiles(root);
  const uploaded = new Set<string>();
  for (let attempt = 1; attempt <= ATTEMPTS; attempt += 1) {
    const read = await getJson<Pointer>(client, POINTER_KEY);
    const pointer: Pointer = { ...EMPTY, ...read?.value };
    const changed = Object.entries(local).filter(
      ([unit, { hash }]) => pointer.feeds[unit] !== hash,
    );
    // A job that failed to pull must not erase a feed, so only --prune removes one.
    const pruned = prune
      ? Object.keys(pointer.feeds).filter(
          (unit) => inFolders(folders)(unit) && !Object.hasOwn(local, unit),
        )
      : [];
    if (changed.length === 0 && pruned.length === 0) {
      log(`publish-feeds: ${folders.join(", ")} unchanged`);
      return { changed: [], dropped: [] };
    }
    const next: Pointer = {
      feeds: { ...pointer.feeds },
      previous: { ...pointer.previous },
      files: { ...pointer.files },
    };
    const doomed: string[] = [];
    for (const [unit, entry] of changed) {
      if (!uploaded.has(entry.hash)) {
        await uploadUnit(client, root, unit, entry, paths);
        uploaded.add(entry.hash);
      }
      retire(next, unit, doomed);
      next.feeds[unit] = entry.hash;
      next.files[unit] = paths.filter((path) => unitFiles(path, unit));
      log(`  ${unit}: ${pointer.feeds[unit] ?? "new"} -> ${entry.hash}`);
    }
    for (const unit of pruned) {
      retire(next, unit, doomed);
      delete next.feeds[unit];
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
        `publish-feeds: ${changed.length + pruned.length} units moved, ${dropped.length} old versions deleted`,
      );
      return { changed: changed.map(([unit]) => unit), dropped };
    }
    log(
      `publish-feeds: another job moved the pointer first; attempt ${attempt + 1}`,
    );
  }
  throw new Error(`the pointer kept moving under ${ATTEMPTS} attempts`);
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

async function uploadUnit(
  client: S3Like,
  root: string,
  unit: string,
  entry: UnitEntry,
  paths: readonly string[],
): Promise<void> {
  const files = paths.filter((path) => unitFiles(path, unit));
  for (const path of files) {
    await putObject(
      client,
      `d/${entry.hash}/${path}`,
      await readFile(join(root, path)),
    );
  }
}

/** Over the public domain, so a laptop and the test job need no key. */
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
    if (local.length > 0) {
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
    await publishFeeds(r2Client(), PUBLIC_DIR, folders, {
      prune: rest.includes("--prune"),
    });
  } else {
    throw new Error(
      "usage: feeds.ts pull [--refresh] [folders…] | publish [--prune] <folders…>",
    );
  }
}
