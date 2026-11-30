// Where a built shell reads its data, for vite.config.ts and scripts/build-sw.ts alike.

import { hashesOf, readDataUnits } from "./data-units.ts";

export interface DataConfig {
  // Ends in a slash; "/" is the site's own origin.
  base: string;
  units: Record<string, string>;
}

// What the live shell uses; jobs read it, the app has its copy baked in.
export const DEPLOYED_DATA = "https://scenic.hafa.cc/data.json";

/** Null under `vite dev`, which reads plain same-origin paths and no pointer. */
export async function dataConfig(
  command: "serve" | "build",
): Promise<DataConfig | null> {
  if (command === "serve") {
    return null;
  }
  if (process.env.DATA_SOURCE === "live") {
    const response = await fetch(DEPLOYED_DATA);
    if (!response.ok) {
      throw new Error(
        `${DEPLOYED_DATA}: ${response.status} ${response.statusText}`,
      );
    }
    return (await response.json()) as DataConfig;
  }
  const base = process.env.DATA_BASE ?? "/";
  if (!base.endsWith("/")) {
    throw new Error(`DATA_BASE must end in a slash, not ${base}`);
  }
  const units = await readDataUnits().catch((error: unknown) => {
    throw new Error(
      `no .build/data-units.json (${String(error)}): run \`bun run data-units\` after build-tiles`,
    );
  });
  return { base, units: hashesOf(units.deploy) };
}
