<script lang="ts">
import {
  paramsRequest,
  showImageOverlay,
  withinBounds,
} from "../src/tiles/source";
import manifest from "../src/tree-cover/manifest.json";
import { useCity } from "./city-context";
import { getMap } from "./map-context";

// Measured 2017 LiDAR canopy, drawn by the tile worker so overzoom resamples across tile edges.

// Relative to the page, which sits at the site root.
const TILE_URL = "tiles/canopy/{z}/{x}/{y}.webp";
const MAX_NATIVE_ZOOM = 15; // finest baked level

const map = getMap();
const current = useCity();
const cityId = $derived(current().id);

$effect(() => {
  const id = cityId;
  const city = manifest.cities.find((entry) => entry.id === id);
  if (!city?.field.canopy) {
    return;
  }
  return showImageOverlay(
    map,
    "canopy",
    withinBounds(
      city.bounds,
      paramsRequest(() => ({
        kind: "canopy",
        url: TILE_URL,
        maxNativeZoom: MAX_NATIVE_ZOOM,
      })),
    ),
    "canopy",
  );
});
</script>
