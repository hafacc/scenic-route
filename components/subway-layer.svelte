<script lang="ts">
import type { GeoJSONSource } from "maplibre-gl";
import {
  loadSubway,
  SUBWAY_LINES,
  subwayLineFeatures,
} from "../src/map/subway-lines";
import { loadLayerData } from "../src/overlays/status";
import { setLayersVisible } from "../src/tiles/source";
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
  const source = (): GeoJSONSource | undefined =>
    map.getSource<GeoJSONSource>(SUBWAY_LINES);
  const unload = loadLayerData(
    "subway",
    // Relative to the page, which sits at the site root.
    () => loadSubway(`subway/${city.id}.bin`),
    (subway) => {
      source()?.setData(subwayLineFeatures(subway));
      setLayersVisible(map, [SUBWAY_LINES], true);
    },
  );
  return () => {
    unload();
    setLayersVisible(map, [SUBWAY_LINES], false);
    source()?.setData({ type: "FeatureCollection", features: [] });
  };
});
</script>
