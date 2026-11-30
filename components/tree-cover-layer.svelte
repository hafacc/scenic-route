<script module lang="ts">
import { untrack } from "svelte";
import { TREE_COVER_COLOR } from "../src/overlays/colors";
import { treeCoverOpacity } from "../src/overlays/shelter";
import { loadLayerData } from "../src/overlays/status";
import { getResolvedDate, subscribeRouteTime } from "../src/route-time/store";
import {
  forgetCanopyRuns,
  loadCanopyRuns,
  sameGraph,
} from "../src/routing/canopy-runs";
import { loadGraph } from "../src/routing/graph";
import { type CanopyStrokes, canopyStrokes } from "../src/tiles/canopy-strokes";
import {
  paramsRequest,
  refreshSource,
  showImageOverlay,
  withinBounds,
} from "../src/tiles/source";
import StrokeTiles from "../src/tiles/stroke-grid";
import { RASTER_MAX_ZOOM } from "../src/tiles/tree-cover";
import { useCity } from "./city-context";
import { getMap } from "./map-context";

// Below the strokes' zoom a block's stretches are a pixel or two apart, so the tiler's pyramid stands in.
const TILE_URL = "tiles/tree-cover/{city}/{z}/{x}/{y}.webp";
const STROKES = "tree-cover";
const PYRAMID = "tree-cover-pyramid";
</script>

<script lang="ts">
const map = getMap();
const current = useCity();
const cityId = $derived(current().id);

$effect(() => {
  const id = cityId;
  const city = untrack(current);
  // Season moves the opacity alone: the crowns stand where they stand all year.
  const fade = (): void => {
    const opacity = treeCoverOpacity(city, getResolvedDate());
    map.setPaintProperty(STROKES, "raster-opacity", opacity);
    map.setPaintProperty(PYRAMID, "raster-opacity", opacity);
  };
  fade();
  const strokes = new StrokeTiles(TREE_COVER_COLOR, () =>
    refreshSource(STROKES),
  );
  const hideStrokes = showImageOverlay(
    map,
    STROKES,
    withinBounds(city.bounds, strokes.request),
    null,
  );
  // The same overlay further out: one opacity, one legend row.
  const hidePyramid = showImageOverlay(
    map,
    PYRAMID,
    withinBounds(
      city.bounds,
      paramsRequest(() => ({
        kind: "tree-cover",
        url: TILE_URL.replace("{city}", id),
        maxNativeZoom: RASTER_MAX_ZOOM,
        color: TREE_COVER_COLOR,
      })),
    ),
    "treecover",
  );

  // Runs for another deploy's graph are no cover for this one: forgotten, so the next ask fetches again.
  const cut = async (): Promise<CanopyStrokes> => {
    const [graph, runs] = await Promise.all([
      loadGraph(id),
      loadCanopyRuns(id),
    ]);
    if (!sameGraph(graph, runs)) {
      forgetCanopyRuns(id);
      throw new Error("the canopy runs were sampled along another graph");
    }
    return canopyStrokes(graph, runs);
  };
  const unload = loadLayerData("treecover", cut, (loaded) => {
    strokes.setSource(loaded);
  });
  // The store also ticks with the clock and the hour slider; an unmoved opacity costs nothing to set.
  const unsubscribe = subscribeRouteTime(fade);

  return () => {
    unload();
    unsubscribe();
    strokes.dispose();
    hidePyramid();
    hideStrokes();
  };
});
</script>
