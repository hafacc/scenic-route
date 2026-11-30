<script module lang="ts">
import type { GeoJSONSource } from "maplibre-gl";
import { SHED_ENDS_LAYER, SHEDS_SOURCE } from "../src/map/strokes";
import { loadLayerData } from "../src/overlays/status";
import { getResolvedDate, subscribeRouteTime } from "../src/route-time/store";
import { loadGraph, type RoutingGraph } from "../src/routing/graph";
import { loadSheds, type ShedHistory, shedDay } from "../src/routing/sheds";
import { NO_STROKES, strokesGeoJson } from "../src/tiles/path-strokes";
import { shedStrokes } from "../src/tiles/shed-strokes";
import { setLayersVisible } from "../src/tiles/source";
import { useCity } from "./city-context";
import { getMap } from "./map-context";

const LAYERS = [SHEDS_SOURCE, SHED_ENDS_LAYER];
</script>

<script lang="ts">
const map = getMap();
const current = useCity();
const cityId = $derived(current().id);

$effect(() => {
  const id = cityId;
  const source = map.getSource<GeoJSONSource>(SHEDS_SOURCE);
  // A day's sheds are one small set, so MapLibre's own worker tiles them.
  const show = (geojson: ReturnType<typeof strokesGeoJson>): void => {
    source?.setData(geojson);
  };
  setLayersVisible(map, LAYERS, true);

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
          show(strokesGeoJson(cut));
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
    setLayersVisible(map, LAYERS, false);
    show(strokesGeoJson(NO_STROKES));
  };
});
</script>
