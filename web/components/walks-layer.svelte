<script module lang="ts">
import { untrack } from "svelte";
import { WALK_COLOR } from "../src/overlays/colors";
import { loadLayerData } from "../src/overlays/status";
import { familiarField } from "../src/routing/familiar";
import { loadGraph, type RoutingGraph } from "../src/routing/graph";
import {
  paramsRequest,
  refreshSource,
  sendWalkLines,
  showImageOverlay,
  withinBounds,
} from "../src/tiles/source";
import { heatLines } from "../src/walks/heat";
import { walks } from "../src/walks/history";
import { useCity } from "./city-context";
import { getMap } from "./map-context";

// A walk adds a street a minute at most, so a burst of them is redrawn once.
const SETTLE_MS = 2000;
const HEAT = "walks-heat";
</script>

<script lang="ts">
const map = getMap();
const current = useCity();
const cityId = $derived(current().id);

$effect(() => {
  const id = cityId;
  const { bounds } = untrack(current);
  // Another city's lines draw nothing here, and this one's are not cut yet.
  sendWalkLines(new Float64Array(0));
  const hide = showImageOverlay(
    map,
    HEAT,
    withinBounds(
      bounds,
      paramsRequest(() => ({ kind: "walks", color: WALK_COLOR })),
    ),
    null,
  );

  let graph: RoutingGraph | null = null;
  const draw = (): void => {
    if (!graph) {
      return;
    }
    const field = familiarField(graph, walks.records(id), Date.now());
    sendWalkLines(field ? heatLines(graph, field) : new Float64Array(0));
    refreshSource(HEAT);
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
    window.clearTimeout(settle);
    unsubscribe();
    unload();
    hide();
  };
});
</script>
