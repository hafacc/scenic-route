// Moves a deploy's data into the bucket and keeps the bucket to the live deploy and the one before it.
//   upload [--verify]  every deploy unit with no done/ marker: its files under d/<hash>/, then the marker;
//                      and any feed the deploy re-placed, staged under its hash for finish to point at
//   finish             after the Pages deploy: the deploy's manifest, the data generation's pointer
//                      for the native apps, the staged feeds, then retention
//   compare            one-off: the site's copy and the bucket's agree byte for byte

import { createHash } from "node:crypto";
import { readFile, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import sharedGeneration from "../../shared/data-generation.json";
import { isFeedPath, unitOf } from "../src/data/units";
import { cacheControl, contentType } from "./content-type";
import { type DataConfig, DEPLOYED_DATA } from "./data-config";
import {
  DATA_UNITS_PATH,
  type DataUnits,
  dataFiles,
  groupUnits,
  hashesOf,
  PUBLIC_DIR,
  readDataUnits,
  type UnitEntry,
} from "./data-units";
import {
  moveFeeds,
  POINTER_KEY,
  type Pointer,
  PULLED_FEEDS_PATH,
  type StagedFeed,
  stageFeed,
} from "./feeds";
import {
  deleteKeys,
  getJson,
  listPrefix,
  PUBLIC_BASE,
  pooled,
  putObject,
  r2Client,
  type S3Like,
} from "./r2";

// The feed units replace-sheds re-placed, and what the upload staged for each.
export const REPLACED_FEEDS_PATH = join(
  dirname(DATA_UNITS_PATH),
  "replaced-feeds.json",
);
export const PENDING_FEEDS_PATH = join(
  dirname(DATA_UNITS_PATH),
  "pending-feeds.json",
);

// Keep-alive connections; R2 takes far more, but the runner's upload link is the limit.
const PUT_LANES = 48;
// The live deploy and the one before it, which a shell not yet updated still reads.
const KEPT_MANIFESTS = 2;
// Of R2's 10 GB free tier.
const WARN_BYTES = 8e9;
// The newest pointer of each of this many generations keeps its units, so an older app still reads.
const KEPT_GENERATIONS = 2;

/** The data generation this checkout's readers understand; bumped when a reader would misread a file. */
export const DATA_GENERATION: number = sharedGeneration.generation;

const DATA_POINTER_PREFIX = "live/data-";

export interface Manifest {
  sha: string;
  at: string;
  base: string;
  // Absent from manifests written before generations existed.
  generation?: number;
  units: Record<string, UnitEntry>;
  pendingFeeds: Record<string, string>;
}

/** What an installed app built for one data generation reads: `live/data-<generation>.json`. */
export interface DataPointer {
  generation: number;
  base: string;
  units: Record<string, string>; // the same map as the shell's data.json
  feeds: string; // the feed pointer's key
  at: string;
}

/** The bucket key of a generation's data pointer. */
export function dataPointerKey(generation: number): string {
  return `${DATA_POINTER_PREFIX}${generation}.json`;
}

// Null for a key under the prefix that is not a generation's pointer.
function pointerGeneration(key: string): number | null {
  const match = /^live\/data-(\d+)\.json$/.exec(key);
  return match === null ? null : Number(match[1]);
}

export interface Marker {
  unit: string;
  files: number;
  bytes: number;
  at: string;
}

function marked(listed: readonly { key: string }[]): Set<string> {
  return new Set(listed.map(({ key }) => key.slice("done/".length)));
}

export interface Uploaded {
  unit: string;
  hash: string;
  files: string[];
}

/**
 * Only units whose hash has no marker; an unmarked prefix left by a cut-short run is re-sent whole.
 */
export async function uploadUnits(
  client: S3Like,
  root: string,
  units: DataUnits,
  log: (line: string) => void = console.log,
): Promise<Uploaded[]> {
  const done = marked(await listPrefix(client, "done/"));
  const wanted = Object.entries(units.deploy).filter(
    ([, { hash }]) => !done.has(hash),
  );
  if (wanted.length === 0) {
    log("r2-upload: every deploy unit is already in the bucket");
    return [];
  }
  const files = groupUnits(
    (await dataFiles(root)).filter((path) => !isFeedPath(path)),
  );
  const uploaded: Uploaded[] = [];
  for (const [unit, entry] of wanted) {
    const started = performance.now();
    const paths = files.get(unit) ?? [];
    if (paths.length !== entry.files) {
      throw new Error(
        `${unit}: public/ holds ${paths.length} files and data-units.json says ${entry.files}; rerun data-units`,
      );
    }
    let acknowledged = 0;
    await pooled(paths, PUT_LANES, async (path) => {
      await putObject(
        client,
        `d/${entry.hash}/${path}`,
        await readFile(join(root, path)),
      );
      acknowledged += 1;
    });
    if (acknowledged !== entry.files) {
      throw new Error(
        `${unit}: ${acknowledged} of ${entry.files} puts acknowledged`,
      );
    }
    const marker: Marker = {
      unit,
      files: entry.files,
      bytes: entry.bytes,
      at: new Date().toISOString(),
    };
    await putObject(client, `done/${entry.hash}`, JSON.stringify(marker));
    uploaded.push({ unit, hash: entry.hash, files: paths });
    log(
      `  ${unit} ${entry.hash}: ${entry.files} files, ${(entry.bytes / 1e6).toFixed(1)} MB, ${((performance.now() - started) / 1000).toFixed(1)} s`,
    );
  }
  log(
    `r2-upload: ${uploaded.length} of ${Object.keys(units.deploy).length} units uploaded`,
  );
  return uploaded;
}

// One marked object per extension through the public domain: headers as stored, never a Content-Encoding.
async function verifyHeaders(uploaded: readonly Uploaded[]): Promise<void> {
  const byExtension = new Map<string, string>();
  for (const { hash, files } of uploaded) {
    for (const path of files) {
      const extension = path.slice(path.lastIndexOf("."));
      if (!byExtension.has(extension)) {
        byExtension.set(extension, `d/${hash}/${path}`);
      }
    }
  }
  const wrong: string[] = [];
  for (const key of byExtension.values()) {
    const response = await fetch(`${PUBLIC_BASE}${key}`, {
      headers: { "Accept-Encoding": "identity" },
    });
    await response.arrayBuffer();
    const seen = {
      status: response.status,
      type: response.headers.get("content-type"),
      cache: response.headers.get("cache-control"),
      encoding: response.headers.get("content-encoding"),
    };
    console.log(`  verify ${key}: ${JSON.stringify(seen)}`);
    if (
      seen.status !== 200 ||
      seen.type !== contentType(key) ||
      seen.cache !== cacheControl(key) ||
      seen.encoding !== null
    ) {
      wrong.push(key);
    }
  }
  if (wrong.length > 0) {
    throw new Error(`served with the wrong headers: ${wrong.join(", ")}`);
  }
}

/** A deploy manifest's key; the stamp leads, so name order is time order. */
export function manifestKey(at: Date, sha: string): string {
  const stamp = at
    .toISOString()
    .replace(/[-:]/g, "")
    .replace(/\.\d+Z$/, "Z");
  return `manifests/${stamp}-${sha.slice(0, 12)}.json`;
}

export interface Collected {
  dropped: string[];
  keptBytes: number;
}

/**
 * Writes this deploy's manifest and its generation's data pointer, then deletes every unit that
 * neither the newest two manifests nor the newest two generations' pointers name.
 */
export async function finishDeploy(
  client: S3Like,
  manifest: Manifest,
  at: Date,
  pending: Readonly<Record<string, StagedFeed>> = {},
  log: (line: string) => void = console.log,
): Promise<Collected> {
  await putObject(
    client,
    manifestKey(at, manifest.sha),
    JSON.stringify(manifest),
  );
  const generation = manifest.generation ?? DATA_GENERATION;
  const dataPointer: DataPointer = {
    generation,
    base: manifest.base,
    units: hashesOf(manifest.units),
    feeds: POINTER_KEY,
    at: manifest.at,
  };
  await putObject(
    client,
    dataPointerKey(generation),
    `${JSON.stringify(dataPointer)}\n`,
  );
  if (Object.keys(pending).length > 0) {
    await moveFeeds(client, pending, log);
  }
  // The stamp leads the key, so name order is time order.
  const manifests = (await listPrefix(client, "manifests/"))
    .map(({ key }) => key)
    .sort();
  const kept = manifests.slice(-KEPT_MANIFESTS);
  const named = new Set<string>();
  const units = new Map<string, UnitEntry>();
  for (const key of kept) {
    const read = await getJson<Manifest>(client, key);
    if (read === null) {
      throw new Error(`${key} was listed but could not be read`);
    }
    for (const entry of Object.values(read.value.units)) {
      named.add(entry.hash);
      units.set(entry.hash, entry);
    }
    for (const hash of Object.values(read.value.pendingFeeds ?? {})) {
      named.add(hash);
    }
  }
  // A staged feed the pointer took on stays while it names it; the feed publish retires it from there.
  const pointer = await getJson<Pointer>(client, POINTER_KEY);
  for (const hash of [
    ...Object.values(pointer?.value.feeds ?? {}),
    ...Object.values(pointer?.value.previous ?? {}),
  ]) {
    named.add(hash);
  }
  // A superseded generation's pointer stops moving, and an app built for it reads frozen data.
  const allGenerations = (await listPrefix(client, DATA_POINTER_PREFIX))
    .map(({ key }) => pointerGeneration(key))
    .filter((found): found is number => found !== null)
    .sort((left, right) => left - right);
  const generations = allGenerations.slice(-KEPT_GENERATIONS);
  // Gone before its units are, so an app that old finds no pointer rather than one naming deleted files.
  await deleteKeys(
    client,
    allGenerations.slice(0, -KEPT_GENERATIONS).map(dataPointerKey),
  );
  for (const kept of generations) {
    const read = await getJson<DataPointer>(client, dataPointerKey(kept));
    if (read === null) {
      throw new Error(
        `${dataPointerKey(kept)} was listed but could not be read`,
      );
    }
    for (const hash of Object.values(read.value.units)) {
      named.add(hash);
    }
  }
  const dropped: string[] = [];
  for (const hash of marked(await listPrefix(client, "done/"))) {
    if (named.has(hash)) {
      continue;
    }
    // The marker first, so a run cut short leaves a prefix nobody can mistake for whole.
    await deleteKeys(client, [`done/${hash}`]);
    const keys = (await listPrefix(client, `d/${hash}/`)).map(({ key }) => key);
    await deleteKeys(client, keys);
    dropped.push(hash);
    log(`  dropped ${hash}: ${keys.length} objects`);
  }
  await deleteKeys(client, manifests.slice(0, -KEPT_MANIFESTS));
  const keptBytes = [...units.values()].reduce(
    (total, { bytes }) => total + bytes,
    0,
  );
  log(
    `r2-finish: ${kept.length} deploys kept, ${dropped.length} units dropped, ${(keptBytes / 1e9).toFixed(2)} GB of deploy data held`,
  );
  if (keptBytes > WARN_BYTES) {
    log(
      `::warning::the bucket holds ${(keptBytes / 1e9).toFixed(2)} GB of deploy data, near R2's 10 GB free tier`,
    );
  }
  return { dropped, keptBytes };
}

// The pointer moves only in finish, after Pages serves the graph the re-placed sheds are keyed to.
async function stagePending(client: S3Like, units: DataUnits): Promise<void> {
  const replaced = JSON.parse(
    (await readFile(REPLACED_FEEDS_PATH, "utf-8").catch(() => null)) ?? "[]",
  ) as string[];
  const pulled = JSON.parse(
    (await readFile(PULLED_FEEDS_PATH, "utf-8").catch(() => null)) ?? "{}",
  ) as Record<string, string>;
  const pending: Record<string, StagedFeed> = {};
  for (const unit of replaced) {
    const entry = units.feeds[unit];
    if (entry === undefined) {
      throw new Error(
        `${unit} was re-placed but data-units hashed no such feed`,
      );
    }
    pending[unit] = {
      ...(await stageFeed(client, PUBLIC_DIR, unit, entry.hash)),
      pulled: pulled[unit],
    };
    console.log(`  staged ${unit} ${entry.hash}`);
  }
  await writeFile(PENDING_FEEDS_PATH, `${JSON.stringify(pending)}\n`);
}

async function readPending(): Promise<Record<string, StagedFeed>> {
  const text = await readFile(PENDING_FEEDS_PATH, "utf-8").catch(() => null);
  return text === null ? {} : (JSON.parse(text) as Record<string, StagedFeed>);
}

function sha256(bytes: ArrayBuffer): string {
  return createHash("sha256").update(new Uint8Array(bytes)).digest("hex");
}

// Every non-tile file and a sample of tiles, from the site and the bucket; for the one deploy both serve.
async function compare(sampleTiles: number): Promise<void> {
  const response = await fetch(DEPLOYED_DATA);
  if (!response.ok) {
    throw new Error(`${DEPLOYED_DATA}: ${response.status}`);
  }
  const deployed = (await response.json()) as DataConfig;
  // Only the paths come from this checkout: its bytes may not be the deploy's (graphs differ by OS).
  const paths = (await dataFiles(PUBLIC_DIR)).filter(
    (path) => !isFeedPath(path),
  );
  const tiles = paths.filter((path) => path.startsWith("tiles/"));
  const sampled = [...tiles]
    .sort(() => Math.random() - 0.5)
    .slice(0, sampleTiles);
  const checked = [
    ...paths.filter((path) => !path.startsWith("tiles/")),
    ...sampled,
  ];
  const wrong: string[] = [];
  await pooled(checked, 16, async (path) => {
    const unit = unitOf(path);
    const hash = deployed.units[unit];
    if (hash === undefined) {
      wrong.push(`${path}: its unit is not in the deployed map`);
      return;
    }
    const key = `d/${hash}/${path}`;
    const [site, bucket] = await Promise.all([
      fetch(`https://scenic.hafa.cc/${path}`),
      fetch(`${PUBLIC_BASE}${key}`),
    ]);
    const [siteBytes, bucketBytes] = await Promise.all([
      site.arrayBuffer(),
      bucket.arrayBuffer(),
    ]);
    if (site.status === 404 && bucket.status === 404) {
      // A sparse tile this checkout has and the deploy does not; both sides agree.
      return;
    } else if (
      !site.ok ||
      !bucket.ok ||
      sha256(siteBytes) !== sha256(bucketBytes)
    ) {
      wrong.push(
        `${path}: site ${site.status}, bucket ${bucket.status}, bytes differ`,
      );
    } else if (
      bucket.headers.get("content-type") !== contentType(key) ||
      bucket.headers.get("cache-control") !== cacheControl(key)
    ) {
      wrong.push(
        `${path}: bucket headers ${bucket.headers.get("content-type")} / ${bucket.headers.get("cache-control")}`,
      );
    }
  });
  console.log(`compare: ${checked.length} files, ${wrong.length} wrong`);
  for (const line of wrong.slice(0, 50)) {
    console.log(`  ${line}`);
  }
  if (wrong.length > 0) {
    process.exit(1);
  }
}

if (import.meta.main) {
  const [command, ...flags] = process.argv.slice(2);
  if (command === "upload") {
    const uploaded = await uploadUnits(
      r2Client(),
      PUBLIC_DIR,
      await readDataUnits(),
    );
    if (flags.includes("--verify") && uploaded.length > 0) {
      await verifyHeaders(uploaded);
    }
    await stagePending(r2Client(), await readDataUnits());
  } else if (command === "finish") {
    const sha = process.env.GITHUB_SHA;
    if (!sha) {
      throw new Error("finish names the deploy by GITHUB_SHA");
    }
    const units = await readDataUnits();
    const pending = await readPending();
    const base = process.env.DATA_BASE ?? PUBLIC_BASE;
    const at = new Date();
    await finishDeploy(
      r2Client(),
      {
        sha,
        at: at.toISOString(),
        base,
        generation: DATA_GENERATION,
        units: units.deploy,
        pendingFeeds: Object.fromEntries(
          Object.entries(pending).map(([unit, { hash }]) => [unit, hash]),
        ),
      },
      at,
      pending,
    );
  } else if (command === "compare") {
    await compare(500);
  } else {
    throw new Error("usage: r2-deploy.ts upload [--verify] | finish | compare");
  }
}
