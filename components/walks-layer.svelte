<script module lang="ts">
import { untrack } from "svelte";
import { WALK_COLOR } from "../src/overlays/colors";
import { loadLayerData } from "../src/overlays/status";
import { familiarField } from "../src/routing/familiar";
import { loadGraph, type RoutingGraph } from "../src/routing/graph";
import { NO_STROKES } from "../src/tiles/path-strokes";
import {
  paramsRequest,
  refreshSource,
  showImageOverlay,
  withinBounds,
} from "../src/tiles/source";
import StrokeTiles, { readyStrokes } from "../src/tiles/stroke-grid";
import { RASTER_MAX_ZOOM } from "../src/tiles/tree-cover";
import { heatPoints, heatVersion } from "../src/walks/heat";
import { walks } from "../src/walks/history";
import { WALK_BAND_OPACITY, walkStrokes } from "../src/walks/strokes";
import { useCity } from "./city-context";
import { getMap } from "./map-context";
import { sendWalkHeat } from "./sw-messages";

// A walk adds a street a minute at most, so a burst of them is redrawn once.
const SETTLE_MS = 2000;
// Drawn by the service worker from this device's history (src/sw/walks.ts); never fetched from a server.
const TILE_URL = "__walks/heat/{city}/{version}/{z}/{x}/{y}.png";
const HEAT = "walks-heat";
</script>

<script lang="ts">
const map = getMap();
const current = useCity();
const cityId = $derived(current().id);

$effect(() => {
  const id = cityId;
  const { bounds } = untrack(current);
  // One source per band, faded as a layer, so a stronger street is the same indigo laid on thicker.
  const bands = WALK_BAND_OPACITY.map((opacity, band) => {
    const sourceId = `walks-${band}`;
    map.setPaintProperty(sourceId, "raster-opacity", opacity);
    const strokes = new StrokeTiles(WALK_COLOR, () => refreshSource(sourceId));
    const hide = showImageOverlay(
      map,
      sourceId,
      withinBounds(bounds, strokes.request),
      null,
    );
    return { strokes, hide };
  });
  // No points are held for this version, so until the worker has them the tiles read as empty ground.
  let version = "0";
  const hideHeat = showImageOverlay(
    map,
    HEAT,
    withinBounds(
      bounds,
      paramsRequest(() => ({
        kind: "tree-cover",
        url: TILE_URL.replace("{city}", id).replace("{version}", version),
        maxNativeZoom: RASTER_MAX_ZOOM,
        color: WALK_COLOR,
      })),
    ),
    null,
  );

  let graph: RoutingGraph | null = null;
  let live = true;
  const draw = (): void => {
    if (!graph) {
      return;
    }
    const field = familiarField(graph, walks.records(id), Date.now());
    const strokes = field ? walkStrokes(graph, field) : [];
    bands.forEach(({ strokes: tiles }, band) => {
      tiles.setSource(readyStrokes(strokes[band] ?? NO_STROKES));
    });
    const points = field ? heatPoints(graph, field) : new Float64Array(0);
    const next = heatVersion(points);
    void sendWalkHeat(id, next, points).then(() => {
      if (live && next !== version) {
        version = next;
        refreshSource(HEAT);
      }
    });
  };

  const unload = loadLayerData(
    "walks",
    () => loadGraph(id),
    (loaded) => {
      graph = loaded;
      draw();
    },
  );
  let settle = 0;
  const unsubscribe = walks.subscribe(() => {
    window.clearTimeout(settle);
    settle = window.setTimeout(draw, SETTLE_MS);
  });

  return () => {
    live = false;
    window.clearTimeout(settle);
    unsubscribe();
    unload();
    hideHeat();
    for (const { strokes, hide } of bands) {
      strokes.dispose();
      hide();
    }
  };
});
</script>
