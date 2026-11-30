<script lang="ts">
import {
  paramsRequest,
  showImageOverlay,
  withinBounds,
} from "../src/tiles/source";
import manifest from "../src/tree-cover/manifest.json";
import { useCity } from "./city-context";
import { getMap } from "./map-context";

// Under the lines, since an areal wash would hide a line drawn beneath it.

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
  const url = `industrial/${city.id}.bin`;
  return showImageOverlay(
    map,
    "industrial",
    withinBounds(
      city.bounds,
      paramsRequest(() => ({ kind: "industrial", url })),
    ),
    "industrial",
  );
});
</script>
