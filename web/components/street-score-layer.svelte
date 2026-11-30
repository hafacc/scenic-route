<script lang="ts">
import { STREET_SCORE_SOURCE } from "../src/map/street-score";
import {
  showVectorOverlay,
  withinBounds,
  workerVectorRequest,
} from "../src/tiles/source";
import manifest from "../src/tree-cover/manifest.json";
import { useCity } from "./city-context";
import { getMap } from "./map-context";

// Every sidewalk in the canopy ramp, over the fill; below z13 the lines are hairlines.

const map = getMap();
const current = useCity();
const cityId = $derived(current().id);

$effect(() => {
  const id = cityId;
  const city = manifest.cities.find((entry) => entry.id === id);
  if (!city) {
    return;
  }
  return showVectorOverlay(
    map,
    STREET_SCORE_SOURCE,
    [STREET_SCORE_SOURCE],
    withinBounds(
      city.bounds,
      workerVectorRequest(() => ({ kind: "street-score" })),
    ),
    "canopy",
  );
});
</script>
