<script lang="ts">
import type { MapMouseEvent } from "maplibre-gl";
import { onMount } from "svelte";
import { getMap } from "../map-context";

interface Props {
  onMapPick: (lat: number, lng: number) => void;
}

const { onMapPick }: Props = $props();
const map = getMap();

// Mounted only while picking.
onMount(() => {
  const picked = (event: MapMouseEvent): void => {
    onMapPick(event.lngLat.lat, event.lngLat.lng);
  };
  map.on("click", picked);
  return () => {
    map.off("click", picked);
  };
});
</script>
