<script lang="ts">
import type { GeoJSONSource } from "maplibre-gl";
import { untrack } from "svelte";
import {
  bulletImages,
  loadStations,
  STATION_LAYERS,
  STATION_SOURCE,
  type Stations,
  stationFeatures,
} from "../src/map/stations";
import { loadLayerData } from "../src/overlays/status";
import type { ThemeName } from "../src/theme/palette";
import { setLayersVisible } from "../src/tiles/source";
import manifest from "../src/tree-cover/manifest.json";
import { useCity } from "./city-context";
import { getMap } from "./map-context";
import { useMapTheme } from "./use-map-theme.svelte";

// Stations ride with the subway lines: discs, then each station's bullets, and names over the map's.

const map = getMap();
const current = useCity();
const cityId = $derived(current().id);
const theme = useMapTheme();
const layers = Object.values(STATION_LAYERS);

// The stations drawn, and the theme their bullet images were drawn in.
let shown: { city: string; stations: Stations; theme: ThemeName } | null = null;
// The bullet images the map holds.
const added = new Set<string>();

// Bullets take the theme's lifted colors, so each theme has its own drawing of every block.
function drawImages(city: string, stations: Stations, themeName: ThemeName) {
  const ratio = map.getPixelRatio();
  for (const [id, image] of bulletImages(city, stations, themeName, ratio)) {
    if (added.has(id)) {
      map.updateImage(id, image);
    } else {
      map.addImage(id, image, { pixelRatio: ratio });
      added.add(id);
    }
  }
}

$effect(() => {
  const id = cityId;
  const city = manifest.cities.find((entry) => entry.id === id);
  if (!city) {
    return;
  }
  const source = (): GeoJSONSource | undefined =>
    map.getSource<GeoJSONSource>(STATION_SOURCE);
  const unload = loadLayerData(
    "subway",
    () => loadStations(`subway/${city.id}.bin`),
    (stations) => {
      const drawnIn = untrack(() => theme.current);
      drawImages(city.id, stations, drawnIn);
      source()?.setData(stationFeatures(city.id, stations));
      setLayersVisible(map, layers, true);
      shown = { city: city.id, stations, theme: drawnIn };
    },
  );
  return () => {
    unload();
    shown = null;
    setLayersVisible(map, layers, false);
    source()?.setData({ type: "FeatureCollection", features: [] });
    for (const image of added) {
      map.removeImage(image);
    }
    added.clear();
  };
});

$effect(() => {
  const next = theme.current;
  const loaded = shown;
  if (loaded && next !== loaded.theme) {
    drawImages(loaded.city, loaded.stations, next);
    loaded.theme = next;
  }
});
</script>
