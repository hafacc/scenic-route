<script lang="ts">
import { genusFilter, TREE_DOTS_SOURCE } from "../src/map/tree-dots";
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
  // The legend's selection is a filter on the drawn tiles, so a toggle encodes nothing again.
  const applyFilter = (): void => {
    map.setFilter(TREE_DOTS_SOURCE, genusFilter(getEnabledGenera()));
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
  const unsubscribe = subscribeGenusFilter(applyFilter);
  return () => {
    unsubscribe();
    hide();
  };
});
</script>
