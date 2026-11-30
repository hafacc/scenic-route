<script lang="ts">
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

// From z15 each tree is a disc over the genus wash, which is too soft to show one.

const map = getMap();
const current = useCity();
const cityId = $derived(current().id);

$effect(() => {
  const id = cityId;
  const city = manifest.cities.find((entry) => entry.id === id);
  if (!city?.field.genus) {
    return;
  }
  const file = city.field.trees.file;
  const hide = showImageOverlay(
    map,
    "tree-dots",
    withinBounds(
      city.bounds,
      // The selection rides on each tile request, so a toggle's refresh picks up the new one.
      paramsRequest(() => ({
        kind: "tree-dots",
        file,
        enabled: [...getEnabledGenera()],
      })),
    ),
    "genus",
  );
  const unsubscribe = subscribeGenusFilter(() => refreshSource("tree-dots"));
  return () => {
    unsubscribe();
    hide();
  };
});
</script>
