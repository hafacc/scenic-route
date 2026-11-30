<script lang="ts">
import type { GeoJSONSource } from "maplibre-gl";
import {
  AREA_LAYERS,
  type AreaOverlayId,
  loadAreaFeatures,
} from "../src/map/areas";
import { loadLayerData } from "../src/overlays/status";
import { setLayersVisible } from "../src/tiles/source";
import manifest from "../src/tree-cover/manifest.json";
import { useCity } from "./city-context";
import { getMap } from "./map-context";

interface Props {
  overlay: AreaOverlayId; // also the map source and its blob's directory
}

const { overlay }: Props = $props();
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
  const layers = AREA_LAYERS[overlay];
  // Relative to the page, which sits at the site root.
  const url = `${overlay}/${city.id}.bin`;
  const unload = loadLayerData(
    overlay,
    () => loadAreaFeatures(url),
    (features) => {
      source()?.setData(features);
      setLayersVisible(map, layers, true);
    },
  );
  return () => {
    unload();
    setLayersVisible(map, layers, false);
    source()?.setData({ type: "FeatureCollection", features: [] });
  };
});
</script>
