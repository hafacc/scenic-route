<script lang="ts">
import type { GeoJSONSource } from "maplibre-gl";
import {
  LINE_LAYERS,
  type LineOverlayId,
  loadLineFeatures,
} from "../src/map/lines";
import { loadLayerData } from "../src/overlays/status";
import { setLayersVisible } from "../src/tiles/source";
import manifest from "../src/tree-cover/manifest.json";
import { useCity } from "./city-context";
import { getMap } from "./map-context";

interface Props {
  overlay: LineOverlayId; // also the map source it draws into
  dir: string; // blob at <dir>/<city>.bin
  format: "hway" | "ferr";
}

const { overlay, dir, format }: Props = $props();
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
    map.getSource<GeoJSONSource>(overlay);
  // Relative to the page, which sits at the site root.
  const url = `${dir}/${city.id}.bin`;
  const unload = loadLayerData(
    overlay,
    () => loadLineFeatures(url, format),
    (features) => {
      source()?.setData(features);
      setLayersVisible(map, LINE_LAYERS[overlay], true);
    },
  );
  return () => {
    unload();
    setLayersVisible(map, LINE_LAYERS[overlay], false);
    source()?.setData({ type: "FeatureCollection", features: [] });
  };
});
</script>
