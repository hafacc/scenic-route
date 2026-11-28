// What the live shell serves, read off its data.json; for the jobs that must match the deployed graph.
//   pull-deployed   downloads each city's graph and point sets into public/ for the search builders

import { appendFile, mkdir, rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { CITIES } from "../src/cities";
import { unitOf } from "../src/data/units";
import { type DataConfig, DEPLOYED_DATA } from "./data-config";
import { PUBLIC_DIR } from "./data-units";

// Before the first deploy that writes data.json, the site still serves its data at the plain paths.
const SITE = "https://scenic.hafa.cc/";

let deployed: Promise<DataConfig | null> | null = null;

function deployedData(): Promise<DataConfig | null> {
  deployed ??= (async () => {
    const response = await fetch(DEPLOYED_DATA, { cache: "no-cache" });
    if (response.status === 404) {
      return null;
    } else if (!response.ok) {
      throw new Error(
        `${DEPLOYED_DATA}: ${response.status} ${response.statusText}`,
      );
    }
    return (await response.json()) as DataConfig;
  })();
  return deployed;
}

/** Null when the live deploy has no such unit. */
export async function deployedUrl(path: string): Promise<string | null> {
  const data = await deployedData();
  if (data === null) {
    return `${SITE}${path}`;
  }
  const hash = data.units[unitOf(path)];
  return hash === undefined
    ? null
    : `${new URL(data.base, SITE).href}d/${hash}/${path}`;
}

// False for a file the live deploy does not have.
async function download(path: string): Promise<boolean> {
  const url = await deployedUrl(path);
  const target = join(PUBLIC_DIR, path);
  if (url === null) {
    await rm(target, { force: true });
    return false;
  }
  const response = await fetch(url);
  if (response.status === 404) {
    await rm(target, { force: true });
    return false;
  } else if (!response.ok) {
    throw new Error(`${url}: ${response.status} ${response.statusText}`);
  }
  await mkdir(dirname(target), { recursive: true });
  await writeFile(target, new Uint8Array(await response.arrayBuffer()));
  return true;
}

const POINT_SETS = ["art", "dining", "landmarks", "legacy", "subway"];

// Indexes the deployed graph, so every name is one the app can route to; a city with no graph keeps its index.
async function pullDeployed(): Promise<void> {
  const served: string[] = [];
  for (const { id } of CITIES) {
    const graph = await download(`routing/${id}.bin`);
    const version = await download(`routing/${id}.version.json`);
    if (graph && version) {
      served.push(id);
    } else {
      await rm(join(PUBLIC_DIR, `routing/${id}.bin`), { force: true });
      await rm(join(PUBLIC_DIR, `routing/${id}.version.json`), {
        force: true,
      });
      console.log(
        `::warning::the deployed site serves no routing graph for ${id}; its search index is not rebuilt`,
      );
    }
    for (const set of POINT_SETS) {
      await download(`${set}/${id}.bin`);
    }
  }
  console.log(`pull-deployed: graphs for ${served.join(", ") || "no city"}`);
  const env = process.env.GITHUB_ENV;
  if (env) {
    await appendFile(env, `SEARCH_CITIES=${served.join(" ")}\n`);
  }
}

if (import.meta.main) {
  await pullDeployed();
}
