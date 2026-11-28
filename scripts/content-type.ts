// The headers every data object carries, shared by the uploader and the local data server.
// Never a Content-Encoding: `*.bin.gz` is opaque bytes the app inflates itself.

const TYPES: Readonly<Record<string, string>> = {
  ".webp": "image/webp",
  ".png": "image/png",
  // On Cloudflare's compress-on-the-fly list, so these travel compressed; .bin and .gz do not.
  ".json": "application/json",
  ".tsv": "text/plain; charset=utf-8",
};

/** Content-Type for a data path, by its extension. */
export function contentType(path: string): string {
  const dot = path.lastIndexOf(".");
  const extension = dot === -1 ? "" : path.slice(dot);
  return TYPES[extension] ?? "application/octet-stream";
}

/**
 * Cache-Control for a bucket key; every object carries one, since the zone's cache rule bypasses
 * those without.
 */
export function cacheControl(key: string): string {
  if (key.startsWith("d/")) {
    return "public, max-age=31536000, immutable";
  } else if (key === "live/feeds.json") {
    return "public, max-age=300";
  } else {
    return "no-cache";
  }
}
