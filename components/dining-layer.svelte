<script lang="ts">
import {
  paramsRequest,
  showImageOverlay,
  withinBounds,
} from "../src/tiles/source";
import manifest from "../src/tree-cover/manifest.json";
import { useCity } from "./city-context";
import { getMap } from "./map-context";

// Over canopy, under lines and POIs; the raster overview stays legible from z10.

const map = getMap();
const current = useCity();
const cityId = $derived(current().id);

$effect(() => {
  const id = cityId;
  const city = manifest.cities.find((entry) => entry.id === id);
  if (!city) {
    return;
  }
  return showImageOverlay(
    map,
    "commercial",
    withinBounds(
      city.bounds,
      paramsRequest(() => ({ kind: "commercial" })),
    ),
    "commercial",
  );
});
</script>
