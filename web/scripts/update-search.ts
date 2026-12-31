// Rebuilds and tests each city's search files on their own; for the monthly job.
//   update-search   SEARCH_CITIES, space-separated, narrows the run
// Failing cities are listed in the step's `failed` output, so the job can publish the rest and then
// end red.

import { spawn } from "node:child_process";
import { once } from "node:events";
import { appendFile, rm } from "node:fs/promises";
import { join } from "node:path";
import { PUBLIC_DIR } from "./data-units";
import { citiesToIndex } from "./search-index";

/** The feed folders holding one file per city, which must move together: an index names addresses. */
export const SEARCH_FOLDERS = ["addresses", "search"] as const;

/** Runs one command with extra environment variables, and says whether it succeeded. */
export type Run = (
  command: readonly string[],
  env: Readonly<Record<string, string>>,
) => Promise<boolean>;

/**
 * Rebuild and test each city's files under `root`, and return the cities that failed.
 *
 * A failing city's files are deleted, because `publish-feeds` leaves the live copy of a file it does
 * not find.
 */
export async function updateSearch(
  cities: readonly string[],
  root: string,
  run: Run,
): Promise<string[]> {
  const failed: string[] = [];
  for (const city of cities) {
    const steps: [string[], Record<string, string>][] = [
      [["bun", "run", "update-addresses", city], {}],
      [["bun", "run", "update-places", city], {}],
      [["bun", "run", "update-search-index"], { SEARCH_CITIES: city }],
      [["bun", "test", "src/search"], { PUBLIC: root, TEST_CITY: city }],
    ];
    for (const [command, env] of steps) {
      if (!(await run(command, env))) {
        console.error(
          `::error::${city}: ${command.join(" ")} failed, so its live search files stay`,
        );
        for (const folder of SEARCH_FOLDERS) {
          await rm(join(root, folder, `${city}.bin.gz`), { force: true });
        }
        failed.push(city);
        break;
      }
    }
  }
  return failed;
}

const runHere: Run = async ([program, ...args], env) => {
  const child = spawn(program, args, {
    cwd: join(import.meta.dirname, ".."),
    env: { ...process.env, ...env },
    stdio: ["ignore", "inherit", "inherit"],
  });
  const [code] = await once(child, "exit");
  return code === 0;
};

if (import.meta.main) {
  const failed = await updateSearch(citiesToIndex(), PUBLIC_DIR, runHere);
  const output = process.env.GITHUB_OUTPUT;
  if (output) {
    await appendFile(output, `failed=${failed.join(" ")}\n`);
  } else if (failed.length > 0) {
    process.exitCode = 1;
  }
}
