<script lang="ts">
import {
  paramsRequest,
  showImageOverlay,
  withinBounds,
} from "../src/tiles/source";
import manifest from "../src/tree-cover/manifest.json";
import { useCity } from "./city-context";
import { getMap } from "./map-context";

// The broadest areal wash on the map, so it sits under every finer layer or would hide it.

const map = getMap();
const current = useCity();
const cityId = $derived(current().id);

$effect(() => {
  const id = cityId;
  const city = manifest.cities.find((entry) => entry.id === id);
  if (!city) {
    return;
  }
  // Relative to the page, which sits at the site root.
  const url = `historic/${city.id}.bin`;
  return showImageOverlay(
    map,
    "historic",
    withinBounds(
      city.bounds,
      paramsRequest(() => ({ kind: "historic", url })),
    ),
    "historic",
  );
});
</script>
