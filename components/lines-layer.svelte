<script lang="ts">
import type { OverlayId } from "../src/overlays/registry";
import type { ThemeName } from "../src/theme/palette";
import {
  paramsRequest,
  showImageOverlay,
  withinBounds,
} from "../src/tiles/source";
import manifest from "../src/tree-cover/manifest.json";
import { useCity } from "./city-context";
import { getMap } from "./map-context";

interface Props {
  overlay: OverlayId; // also the map source and layer it draws into
  dir: string; // blob at <dir>/<city>.bin
  format: "hway" | "ferr";
  color: Record<ThemeName, string>; // CSS stroke color, per theme
}

const { overlay, dir, format, color }: Props = $props();
const map = getMap();
const current = useCity();
const cityId = $derived(current().id);

$effect(() => {
  const id = cityId;
  const city = manifest.cities.find((entry) => entry.id === id);
  if (!city) {
    return;
  }
  // Read here, so a tile request made later carries plain values.
  const paint = { format, color };
  // Relative to the page, which sits at the site root.
  const url = `${dir}/${city.id}.bin`;
  return showImageOverlay(
    map,
    overlay,
    withinBounds(
      city.bounds,
      paramsRequest(() => ({ kind: "lines", url, ...paint })),
    ),
    overlay,
  );
});
</script>
