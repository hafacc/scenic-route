// Moves a deploy's data into the bucket and keeps the bucket to the live deploy and the one before it.
//   upload [--verify]  every deploy unit with no done/ marker: its files under d/<hash>/, then the marker
//   finish             after the Pages deploy: the deploy's manifest, then retention
//   compare            one-off: the site's copy and the bucket's agree byte for byte

import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { isFeedPath, unitOf } from "../src/data/units";
import { cacheControl, contentType } from "./content-type";
import { type DataConfig, DEPLOYED_DATA } from "./data-config";
import {
  type DataUnits,
  dataFiles,
  groupUnits,
  PUBLIC_DIR,
  readDataUnits,
  type UnitEntry,
} from "./data-units";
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

// Keep-alive connections; R2 takes far more, but the runner's upload link is the limit.
const PUT_LANES = 48;
// The live deploy and the one before it, which a shell not yet updated still reads.
const KEPT_MANIFESTS = 2;
// Of R2's 10 GB free tier.
const WARN_BYTES = 8e9;

export interface Manifest {
  sha: string;
  at: string;
  base: string;
  units: Record<string, UnitEntry>;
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

/** Writes this deploy's manifest, then deletes every unit the newest two manifests don't name. */
export async function finishDeploy(
  client: S3Like,
  manifest: Manifest,
  at: Date,
  log: (line: string) => void = console.log,
): Promise<Collected> {
  await putObject(
    client,
    manifestKey(at, manifest.sha),
    JSON.stringify(manifest),
  );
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
  } else if (command === "finish") {
    const sha = process.env.GITHUB_SHA;
    if (!sha) {
      throw new Error("finish names the deploy by GITHUB_SHA");
    }
    const units = await readDataUnits();
    const base = process.env.DATA_BASE ?? PUBLIC_BASE;
    const at = new Date();
    await finishDeploy(
      r2Client(),
      { sha, at: at.toISOString(), base, units: units.deploy },
      at,
    );
  } else if (command === "compare") {
    await compare(500);
  } else {
    throw new Error("usage: r2-deploy.ts upload [--verify] | finish | compare");
  }
}
