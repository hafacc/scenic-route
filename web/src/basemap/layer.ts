// CARTO's terms forbid caching its tiles; Protomaps' allow it, so the service worker caches these.

// Committed on purpose: its CORS allow-list gates it, so localhost needs its own key in .env.local.
// The native apps use it too, sending the site's origin (shared/basemap/).
export const PUBLISHED_KEY = "265db316db1cddf4";
const KEY = process.env.NEXT_PUBLIC_PROTOMAPS_KEY ?? PUBLISHED_KEY;

/** The Protomaps vector tile template for an API key. */
export function basemapUrl(key: string): string {
  return `https://api.protomaps.com/tiles/v4/{z}/{x}/{y}.mvt?key=${key}`;
}

/** The Protomaps vector tile template, key included. */
export const BASEMAP_URL = basemapUrl(KEY);

/** The deepest level Protomaps serves; MapLibre redraws those vectors larger further in. */
export const BASEMAP_MAX_DATA_ZOOM = 15;

/** The credit the map's corner shows. */
export const BASEMAP_ATTRIBUTION =
  '&copy; <a href="https://www.openstreetmap.org/copyright">OSM</a> &middot; <a href="https://protomaps.com">Protomaps</a>';
