// Gzips the pollen-edges pass's rows (public/routing/pollen/<city>/<slot>.bin) into the
// <slot>.bin.gz the client reads, since the tiler has no gzip encoder; runs before data-units hashes.

import { readdir, readFile, rm, stat, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { gzipSync } from "node:zlib";

const ROOT = join(import.meta.dirname, "..", "public", "routing", "pollen");

async function cities(): Promise<string[]> {
  try {
    const entries = await readdir(ROOT, { withFileTypes: true });
    return entries
      .filter((entry) => entry.isDirectory())
      .map((entry) => entry.name);
  } catch {
    return [];
  }
}

for (const city of await cities()) {
  const directory = join(ROOT, city);
  for (const name of await readdir(directory)) {
    if (!name.endsWith(".bin")) {
      continue;
    }
    const path = join(directory, name);
    const raw = await readFile(path);
    const zipped = gzipSync(raw, { level: 9 });
    await writeFile(`${path}.gz`, zipped);
    await rm(path);
    console.log(
      `gzip-pollen-edges: ${city}/${name}: ${(raw.length / 1048576).toFixed(2)} MiB raw, ${((await stat(`${path}.gz`)).size / 1048576).toFixed(2)} MiB gzipped`,
    );
  }
}
