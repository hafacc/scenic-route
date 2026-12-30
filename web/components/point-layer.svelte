<script lang="ts">
import type { GeoJSONSource } from "maplibre-gl";
import {
  loadPoints,
  POINT_OVERLAYS,
  type PointOverlayId,
  pointFeatures,
  pointLayerId,
  pointNameLayerId,
} from "../src/map/points";
import { loadLayerData } from "../src/overlays/status";
import { setLayersVisible } from "../src/tiles/source";
import manifest from "../src/tree-cover/manifest.json";
import { useCity } from "./city-context";
import { getMap } from "./map-context";

interface Props {
  overlay: PointOverlayId; // also the map source its dots and names draw from
}

const { overlay }: Props = $props();
const map = getMap();
const current = useCity();
const cityId = $derived(current().id);

$effect(() => {
  const id = cityId;
  const city = manifest.cities.find((entry) => entry.id === id);
  const spec = POINT_OVERLAYS.find((entry) => entry.id === overlay);
  if (!city || !spec) {
    return;
  }
  const source = (): GeoJSONSource | undefined =>
    map.getSource<GeoJSONSource>(overlay);
  const layers = [pointLayerId(overlay), pointNameLayerId(overlay)];
  const unload = loadLayerData(
    overlay,
    () => loadPoints(`${spec.dir}/${city.id}.bin`, spec.magic),
    (points) => {
      source()?.setData(pointFeatures(points));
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
