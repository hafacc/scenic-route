// Deploy step: re-places every shed city on the graph this deploy built.

import { mkdir, writeFile } from "node:fs/promises";
import { dirname } from "node:path";
import { SHED_CITIES } from "../src/routing/shed-cities";
import { buildSheds, DOB_CITY } from "./build-sheds";
import { REPLACED_FEEDS_PATH } from "./r2-deploy";

/** Re-place the sheds of every shed city; returns the feed units re-placed. */
export async function replaceSheds(): Promise<string[]> {
  const replaced: string[] = [];
  for (const city of SHED_CITIES) {
    // A rebuild can keep every key and still move the pavement under one, which no key-space check sees.
    if (city === DOB_CITY) {
      await buildSheds([]);
      replaced.push(`sheds/${city}`);
    } else {
      throw new Error(`sheds (${city}): no placer for this city's permits`);
    }
  }
  return replaced;
}

if (import.meta.main) {
  const replaced = await replaceSheds();
  await mkdir(dirname(REPLACED_FEEDS_PATH), { recursive: true });
  await writeFile(REPLACED_FEEDS_PATH, `${JSON.stringify(replaced)}\n`);
}
