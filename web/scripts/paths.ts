import { join } from "node:path";

/** The repository root above web/, which holds the tiler's Cargo workspace and the committed sources. */
export const REPO_ROOT = join(import.meta.dirname, "..", "..");
/** The committed sources the scripts write and the tiler reads, `data/<kind>/<id>.bin`. */
export const DATA_DIR = join(REPO_ROOT, "data");
