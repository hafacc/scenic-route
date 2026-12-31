// The core's WebAssembly build, as the worker runs it, over the golden fixtures: the same trips and
// comparisons crates/core/tests makes of the native build. A region whose recorded inputs are not on
// this machine as written is skipped, as the Rust tests skip it.

import { expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { PUBLIC_DIR } from "../scripts/data-units";
import { goldenCity } from "../scripts/golden-routes";
import { FIXTURES_DIR } from "../scripts/shared-json";
import { cityById } from "../src/cities";

interface Fixture {
  trips: unknown[];
  inputs: Record<string, { sha256: string }>;
}

async function staleInput(fixture: Fixture): Promise<string | null> {
  for (const [path, record] of Object.entries(fixture.inputs)) {
    const bytes = await readFile(join(PUBLIC_DIR, path)).catch(() => null);
    if (bytes === null) {
      return `public/${path} is missing`;
    }
    if (createHash("sha256").update(bytes).digest("hex") !== record.sha256) {
      return `public/${path} has changed since the golden routes were written`;
    }
  }
  return null;
}

for (const cityId of ["nyc", "sf", "stl", "phl"]) {
  const read = async (name: string): Promise<Fixture> =>
    JSON.parse(await readFile(join(FIXTURES_DIR, `routes/${name}`), "utf8"));
  const routes = await read(`${cityId}.json`);
  const plans = await read(`${cityId}.plans.json`);
  const stale = (await staleInput(routes)) ?? (await staleInput(plans));
  if (stale !== null) {
    console.log(`${cityId}: skipped, ${stale}`);
  }
  test.skipIf(stale !== null)(
    `${cityId}: the WebAssembly core answers every golden trip as recorded`,
    async () => {
      const city = cityById(cityId);
      if (!city) {
        throw new Error(`no ${cityId} in cities.json`);
      }
      expect(await goldenCity(city, routes.trips.length, true)).toEqual([]);
    },
    600_000,
  );
}
