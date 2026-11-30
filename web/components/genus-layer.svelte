<script lang="ts">
import { settings, subscribeGenusCollapsed } from "../src/settings/store";
import {
  paramsRequest,
  refreshSource,
  showImageOverlay,
  withinBounds,
} from "../src/tiles/source";
import {
  getEnabledGenera,
  subscribeGenusFilter,
} from "../src/tree-cover/genus-filter";
import manifest from "../src/tree-cover/manifest.json";
import { useCity } from "./city-context";
import { getMap } from "./map-context";
import TreeDotsLayer from "./tree-dots-layer.svelte";

// The genus wash, drawn by the tile worker (src/tiles/genus.ts); the live dots join it from z15.

// Relative to the page, which sits at the site root.
const TILE_URL = "tiles/genus-field/{layer}/{z}/{x}/{y}.webp";
const CANOPY_URL = "tiles/canopy/{z}/{x}/{y}.webp";
const MAX_NATIVE_ZOOM = 14; // the genus field's finest; deeper tiles are magnified
const CANOPY_MAX_NATIVE_ZOOM = 15; // the canopy's

const map = getMap();
const current = useCity();
const cityId = $derived(current().id);

$effect(() => {
  const id = cityId;
  const city = manifest.cities.find((entry) => entry.id === id);
  // The wash takes its shape from the canopy, so a city needs both.
  if (!city?.field.genus || !city.field.canopy) {
    return;
  }
  const hide = showImageOverlay(
    map,
    "genus",
    withinBounds(
      city.bounds,
      // The selection rides on each tile request, so a toggle's refresh picks up the new one.
      paramsRequest(() => ({
        kind: "genus",
        url: TILE_URL,
        canopyUrl: CANOPY_URL,
        maxNativeZoom: MAX_NATIVE_ZOOM,
        canopyMaxNativeZoom: CANOPY_MAX_NATIVE_ZOOM,
        enabled: [...getEnabledGenera()],
        plain: settings().genusCollapsed,
      })),
    ),
    "genus",
  );
  const refresh = (): void => refreshSource("genus");
  const unsubscribeFilter = subscribeGenusFilter(refresh);
  const unsubscribeCollapse = subscribeGenusCollapsed(refresh);
  return () => {
    unsubscribeFilter();
    unsubscribeCollapse();
    hide();
  };
});
</script>

<TreeDotsLayer />
