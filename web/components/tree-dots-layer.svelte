<script lang="ts">
import { dotsColor, genusFilter, TREE_DOTS_SOURCE } from "../src/map/tree-dots";
import { settings, subscribeGenusCollapsed } from "../src/settings/store";
import { canopySwatch } from "../src/theme/palette";
import {
  showVectorOverlay,
  withinBounds,
  workerVectorRequest,
} from "../src/tiles/source";
import {
  getEnabledGenera,
  subscribeGenusFilter,
} from "../src/tree-cover/genus-filter";
import manifest from "../src/tree-cover/manifest.json";
import { useCity } from "./city-context";
import { getMap } from "./map-context";
import { useMapTheme } from "./use-map-theme.svelte";

// From z15 each tree is a disc over the genus wash, which is too soft to show one.

const map = getMap();
const current = useCity();
const cityId = $derived(current().id);
const theme = useMapTheme();

$effect(() => {
  const id = cityId;
  const city = manifest.cities.find((entry) => entry.id === id);
  if (!city?.field.genus) {
    return;
  }
  const file = city.field.trees.file;
  // The legend's selection is a filter on the drawn tiles, so a toggle encodes nothing again.
  const applyFilter = (): void => {
    // Collapsed, every tree shows, even one the hidden rows switched off.
    map.setFilter(
      TREE_DOTS_SOURCE,
      settings().genusCollapsed ? null : genusFilter(getEnabledGenera()),
    );
  };
  applyFilter();
  const hide = showVectorOverlay(
    map,
    TREE_DOTS_SOURCE,
    [TREE_DOTS_SOURCE],
    withinBounds(
      city.bounds,
      workerVectorRequest(() => ({ kind: "tree-dots", file })),
    ),
    "genus",
  );
  const unsubscribeFilter = subscribeGenusFilter(applyFilter);
  const unsubscribeCollapse = subscribeGenusCollapsed(applyFilter);
  return () => {
    unsubscribeFilter();
    unsubscribeCollapse();
    hide();
  };
});

$effect(() => {
  const plain = canopySwatch(theme.current);
  const applyColor = (): void => {
    map.setPaintProperty(
      TREE_DOTS_SOURCE,
      "circle-color",
      dotsColor(settings().genusCollapsed ? plain : null),
    );
  };
  applyColor();
  return subscribeGenusCollapsed(applyColor);
});
</script>
