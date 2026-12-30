// The Rust core's WebAssembly build for bun: scripts and tests read the city files off the disk.

import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { type ReadFile, type ReadTile, useCore } from "../src/routing/core";

const WEB = join(import.meta.dirname, "..");
const MODULE = join(WEB, "src/routing/wasm/scenic_wasm_bg.wasm");

let started = false;

/**
 * Instantiates the core for `CoreCity`, building it first when `bun run build-wasm` has not run on
 * this checkout. Every test that routes awaits this, through `core.fixture.ts` or itself.
 */
export async function startCore(): Promise<void> {
  if (started) {
    return;
  }
  if (!existsSync(MODULE)) {
    const built = spawnSync("bun", ["run", "build-wasm"], {
      cwd: WEB,
      stdio: "inherit",
    });
    if (built.status !== 0) {
      throw new Error("bun run build-wasm failed");
    }
  }
  // Imported only now, since the module is written by the build above.
  const bindings = await import("../src/routing/wasm/scenic_wasm");
  bindings.initSync({ module: readFileSync(MODULE) });
  useCore(bindings);
  started = true;
}

/** A reader of files under `root` (usually public/), told of each file it reads. */
export function diskReader(
  root: string,
  onRead: (path: string) => Promise<void> = async () => {},
): ReadFile {
  return async (path) => {
    const full = join(root, path);
    const bytes = await readFile(full).catch(() => null);
    if (bytes === null) {
      return null;
    }
    await onRead(full);
    return new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  };
}

/** A z14 pollen-field tile's RGBA, decoded by libwebp's dwebp (lossless, so any decoder agrees). */
export function diskTiles(
  root: string,
  onRead: (path: string) => Promise<void> = async () => {},
): ReadTile {
  return async (layer, tileX, tileY) => {
    const path = join(
      root,
      `tiles/pollen-field/${layer}/14/${tileX}/${tileY}.webp`,
    );
    if (!existsSync(path)) {
      return null;
    }
    await onRead(path);
    const decoded = spawnSync("dwebp", [path, "-pam", "-o", "-"], {
      maxBuffer: 1 << 20,
    });
    if (decoded.status !== 0) {
      throw new Error(`dwebp ${path}: ${decoded.stderr.toString()}`);
    }
    const pam = decoded.stdout;
    const header = "ENDHDR\n";
    const end = pam.indexOf(header) + header.length;
    return new Uint8Array(pam.buffer, pam.byteOffset + end, 256 * 256 * 4);
  };
}
