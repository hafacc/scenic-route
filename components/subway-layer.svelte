<script lang="ts">
import { paramsRequest, showImageOverlay } from "../src/tiles/source";
import manifest from "../src/tree-cover/manifest.json";
import { useCity } from "./city-context";
import { getMap } from "./map-context";

// No bounds: clipping to the city would cut lines like BART's Transbay Tube mid-bay.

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
  const url = `subway/${city.id}.bin`;
  return showImageOverlay(
    map,
    "subway",
    paramsRequest(() => ({ kind: "subway", url })),
    "subway",
  );
});
</script>
