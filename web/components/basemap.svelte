<script lang="ts">
import type { ErrorEvent, MapSourceDataEvent } from "maplibre-gl";
import { untrack } from "svelte";
import { BASEMAP_SOURCE } from "../src/basemap/rules";
import { mapStyle, paintChanges } from "../src/map/style";
import type { ThemeName } from "../src/theme/palette";
import { getMap } from "./map-context";
import { useMapTheme } from "./use-map-theme.svelte";

// The basemap is part of the map's style; this watches its tiles and flips its colors with the theme.

interface Props {
  // The theme the map's style was built with.
  styleTheme: ThemeName;
  onLost: (lost: boolean) => void;
}

const { styleTheme, onLost }: Props = $props();
const map = getMap();
const theme = useMapTheme();
let shown: ThemeName = untrack(() => styleTheme);

$effect(() => {
  const next = theme.current;
  if (next !== shown) {
    // Paint only: a new style would reset every overlay's visibility and the data set at runtime.
    for (const { layer, property, value } of paintChanges(
      mapStyle(shown),
      mapStyle(next),
    )) {
      map.setPaintProperty(layer, property as never, value as never);
    }
    shown = next;
  }
});

$effect(() => {
  const failed = (event: ErrorEvent & { sourceId?: string }): void => {
    // A pan aborts the tiles it left behind; that is not a fetch failure.
    if (
      event.sourceId === BASEMAP_SOURCE &&
      (event.error as { name?: string } | undefined)?.name !== "AbortError"
    ) {
      onLost(true);
    }
  };
  const loaded = (event: MapSourceDataEvent): void => {
    if (event.sourceId === BASEMAP_SOURCE && event.tile) {
      onLost(false);
    }
  };
  map.on("error", failed);
  map.on("sourcedata", loaded);
  return () => {
    map.off("error", failed);
    map.off("sourcedata", loaded);
    onLost(false);
  };
});
</script>
