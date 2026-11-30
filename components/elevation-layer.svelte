<script lang="ts">
import {
  paramsRequest,
  showImageOverlay,
  withinBounds,
} from "../src/tiles/source";
import manifest from "../src/tree-cover/manifest.json";
import { useCity } from "./city-context";
import { getMap } from "./map-context";

// Tiles bake height, relief and land cover, not color; the tile worker applies the palette.

// Relative to the page, which sits at the site root.
const TILE_URL = "tiles/elevation/{city}/{z}/{x}/{y}.webp";
// Keep in sync with ELEVATION_MAX_ZOOM in crates/tiler/src/elevation.rs.
const MAX_NATIVE_ZOOM = 16;
// Degrees, over the pass's 300 m widening. Unbaked tiles 404, which reads as no terrain.
const BAKED_MARGIN = 0.01;

const map = getMap();
const current = useCity();
const cityId = $derived(current().id);

$effect(() => {
  const id = cityId;
  const city = manifest.cities.find((entry) => entry.id === id);
  if (!city) {
    return;
  }
  const { south, west, north, east } = city.bounds;
  // The pass bakes past the city box by SHORE_REACH_METERS to reach piers and port fill.
  const bounds = {
    south: south - BAKED_MARGIN,
    west: west - BAKED_MARGIN,
    north: north + BAKED_MARGIN,
    east: east + BAKED_MARGIN,
  };
  return showImageOverlay(
    map,
    "elevation",
    withinBounds(
      bounds,
      paramsRequest(() => ({
        kind: "elevation",
        url: TILE_URL.replace("{city}", id),
        maxNativeZoom: MAX_NATIVE_ZOOM,
      })),
    ),
    "elevation",
  );
});
</script>
