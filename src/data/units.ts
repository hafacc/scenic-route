// How the map's data files group into units, each versioned and uploaded as one (scripts/data-units.ts).

// Written by the daily and monthly jobs, found through the feed pointer; everything else changes only with a deploy.
export const FEED_DIRS = [
  "sheds",
  "ferry-schedule",
  "transit-schedule",
  "addresses",
  "search",
  "pollen",
] as const;

/** Whether a data path is a feed's, published by a job rather than a deploy. */
export function isFeedPath(path: string): boolean {
  const head = path.split("/", 1)[0];
  return (FEED_DIRS as readonly string[]).includes(head);
}

// A unit's content hash, per unit.
export type UnitHashes = Readonly<Record<string, string>>;

// The (city, bin) of a display pyramid tile or routing shade fraction, else null.
export interface ShadeKey {
  city: string;
  bin: number;
}

/** The (city, bin) of a display pyramid tile or routing shade fraction, else null. */
export function shadeKey(path: string): ShadeKey | null {
  const parts = path.split("/");
  const [head, kind, city, fourth] = parts;
  if (head === "tiles" && (kind === "shade" || kind === "tree-shade")) {
    // Excludes `buckets.json`, which sits where a bin directory would.
    const bin = binNumber(fourth);
    return bin === null || parts.length < 5 ? null : { city, bin };
  }
  if (head === "routing" && kind === "shade" && parts.length === 4) {
    const bin = fourth?.endsWith(".bin")
      ? binNumber(fourth.slice(0, -".bin".length))
      : null;
    return bin === null ? null : { city, bin };
  }
  return null;
}

function binNumber(text: string | undefined): number | null {
  return text !== undefined && /^\d+$/.test(text) ? Number(text) : null;
}

/** Fine enough that one city's rebuild keeps the other's, coarse enough to bake into the shell. */
export function unitOf(path: string): string {
  const parts = path.split("/");
  // A city's pollen rows are one unit, like a city's tiles.
  const nested =
    parts[0] === "tiles" || (parts[0] === "routing" && parts[1] === "pollen");
  const depth = shadeKey(path) ? 4 : nested ? 3 : 2;
  return parts.slice(0, depth).join("/");
}

/** The hash a unit map names for a unit, never an inherited property. */
export function hashOf(units: UnitHashes, unit: string): string | undefined {
  return Object.hasOwn(units, unit) ? units[unit] : undefined;
}
