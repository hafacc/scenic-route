<script module lang="ts">
import { untrack } from "svelte";
import {
  linesIn,
  STROKE_HANDOFF_ZOOM,
  STROKES_LEVEL,
  STROKES_SOURCE_LAYER,
  standInImage,
  strokeReach,
  TREE_COVER_SOURCE,
} from "../src/map/strokes";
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
  showVectorOverlay,
  withinBounds,
} from "../src/tiles/source";
import StrokeTiles from "../src/tiles/stroke-grid";
import { RASTER_MAX_ZOOM } from "../src/tiles/tree-cover";
import { useCity } from "./city-context";
import { getMap } from "./map-context";

// Below the lines' zoom a block's stretches are a pixel or two apart, so the tiler's pyramid stands in.
const TILE_URL = "tiles/tree-cover/{city}/{z}/{x}/{y}.webp";
const PYRAMID = "tree-cover-pyramid";
</script>

<script lang="ts">
const map = getMap();
const current = useCity();
const cityId = $derived(current().id);

$effect(() => {
  const id = cityId;
  const city = untrack(current);
  let linesDrawn = false;
  // Season moves the opacity alone, which the paint transition fades: the crowns stand all year.
  const fade = (): void => {
    const opacity = treeCoverOpacity(city, getResolvedDate());
    map.setPaintProperty(
      TREE_COVER_SOURCE,
      "line-layer-opacity",
      linesIn(opacity),
    );
    standInImage(map, PYRAMID, opacity, linesDrawn);
  };
  fade();
  const strokes = new StrokeTiles(
    STROKES_SOURCE_LAYER,
    strokeReach(STROKES_LEVEL, STROKE_HANDOFF_ZOOM),
    () => refreshSource(TREE_COVER_SOURCE),
  );
  const hideStrokes = showVectorOverlay(
    map,
    TREE_COVER_SOURCE,
    [TREE_COVER_SOURCE],
    withinBounds(city.bounds, strokes.request),
    null,
    () => {
      if (!linesDrawn) {
        linesDrawn = true;
        fade();
      }
    },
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
    strokes.setSource({
      prepare: (coords, reach) => loaded.prepare(coords, reach),
      strokes: (coords, reach) =>
        loaded
          .strokes(coords, reach)
          .map((set) => ({ strokes: set, tags: {} })),
    });
  });
  // The store also ticks with the clock and the hour slider; an unmoved opacity costs nothing to set.
  const unsubscribe = subscribeRouteTime(fade);

  return () => {
    unload();
    unsubscribe();
    strokes.dispose();
    hidePyramid();
    hideStrokes();
    standInImage(map, PYRAMID, 1, true);
  };
});
</script>
