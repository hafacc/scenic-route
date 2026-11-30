<script module lang="ts">
import { untrack } from "svelte";
import { SHED_COLOR } from "../src/overlays/colors";
import { SHED_OPACITY } from "../src/overlays/shelter";
import { loadLayerData } from "../src/overlays/status";
import { getResolvedDate, subscribeRouteTime } from "../src/route-time/store";
import { loadGraph, type RoutingGraph } from "../src/routing/graph";
import { loadSheds, type ShedHistory, shedDay } from "../src/routing/sheds";
import { shedStrokes } from "../src/tiles/shed-strokes";
import {
  refreshSource,
  showImageOverlay,
  withinBounds,
} from "../src/tiles/source";
import StrokeTiles, { readyStrokes } from "../src/tiles/stroke-grid";
import { useCity } from "./city-context";
import { getMap } from "./map-context";

const SOURCE = "sheds";
</script>

<script lang="ts">
const map = getMap();
const current = useCity();
const cityId = $derived(current().id);

$effect(() => {
  const id = cityId;
  const { bounds } = untrack(current);
  // A deck keeps all the rain off, so its line is drawn at full strength.
  map.setPaintProperty(SOURCE, "raster-opacity", SHED_OPACITY);
  const strokes = new StrokeTiles(SHED_COLOR, () => refreshSource(SOURCE));
  const hide = showImageOverlay(
    map,
    SOURCE,
    withinBounds(bounds, strokes.request),
    null,
  );

  let graph: RoutingGraph | null = null;
  let history: ShedHistory | null = null;
  let drawnDay = Number.NaN;
  let live = true;

  // The store also ticks with the clock and the hour slider, so the rebuild is gated on the day.
  const apply = (): void => {
    if (!graph || !history) {
      return;
    }
    const day = shedDay(getResolvedDate());
    if (day === drawnDay) {
      return;
    }
    drawnDay = day;
    // A date being typed passes through days nobody means; each is dropped as the next arrives.
    void shedStrokes(graph, history, day, () => live && drawnDay === day).then(
      (cut) => {
        if (cut) {
          strokes.setSource(readyStrokes(cut));
        }
      },
    );
  };

  const unload = loadLayerData(
    "scaffolding",
    () => Promise.all([loadGraph(id), loadSheds(id)]),
    ([loaded, sheds]) => {
      graph = loaded;
      history = sheds;
      apply();
    },
  );
  const unsubscribe = subscribeRouteTime(apply);

  return () => {
    live = false;
    unload();
    unsubscribe();
    strokes.dispose();
    hide();
  };
});
</script>
