// Every data fetch's URL: `<base>d/<unit hash>/<path>` in a built shell, the plain same-origin path under `vite dev`.

import { hashOf, type UnitHashes, unitOf } from "./units";

// Pasted in by vite.config.ts at build time; both undefined under `vite dev` and `bun test`.
const DATA_BASE: string | undefined = process.env.DATA_BASE;
const DATA_UNITS = process.env.DATA_UNITS as unknown as UnitHashes | undefined;

let root: string | null = null;

// The site's root, which pages and workers alike can read off `location`.
function siteRoot(): string {
  const origin = globalThis.location?.origin;
  return origin === undefined ? "" : `${origin}/`;
}

/** Absolute, ending in a slash; relative only where there is no `location` (scripts and tests). */
export function dataRoot(): string {
  if (root === null) {
    const site = siteRoot();
    root =
      site === "" ? (DATA_BASE ?? "") : new URL(DATA_BASE ?? "/", site).href;
  }
  return root;
}

/** Tests and bench-alternatives.ts only, which read public/ off the disk. */
export function setDataBase(href: string): void {
  root = href;
}

/** False under `vite dev` and in tests, which read plain paths and no feed pointer. */
export function hasUnitMap(): boolean {
  return DATA_UNITS !== undefined;
}

/** Null when this deploy has no such unit, which is answered like a 404 without asking. */
export function dataUrl(path: string): string | null {
  if (DATA_UNITS === undefined) {
    return `${dataRoot()}${path}`;
  } else {
    const hash = hashOf(DATA_UNITS, unitOf(path));
    return hash === undefined ? null : hashedUrl(hash, path);
  }
}

/** The URL of one file of the unit `hash` names. */
export function hashedUrl(hash: string, path: string): string {
  return `${dataRoot()}d/${hash}/${path}`;
}

/** Same-origin, for what is not data: the walk heat tiles the service worker draws. */
export function siteUrl(path: string): string {
  return `${siteRoot()}${path}`;
}

/** What a missing unit answers, so callers handle it as they handle a missing file. */
export function absent(path: string): Response {
  return new Response(null, {
    status: 404,
    statusText: `${path} is not in this deploy`,
  });
}

/** Fetch a data file by its unit's hash; a unit this deploy lacks answers 404 unasked. */
export function fetchData(path: string): Promise<Response> {
  const url = dataUrl(path);
  return url === null ? Promise.resolve(absent(path)) : fetch(url);
}

/**
 * The data's own origin when it is not the site's, for a preconnect; read off the build-time base.
 */
export function dataOrigin(): string | null {
  return DATA_BASE !== undefined && /^https?:\/\//.test(DATA_BASE)
    ? new URL(DATA_BASE).origin
    : null;
}
