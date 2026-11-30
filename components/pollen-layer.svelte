<script lang="ts">
import {
  dayOfYear,
  pollenLevels,
  pollenTable,
  slotColors,
} from "../src/pollen/calendar";
import {
  getPollenFeed,
  loadPollenFeed,
  seasonsFor,
  subscribePollenFeed,
} from "../src/pollen/feed";
import { getPollenOff, subscribePollenFilter } from "../src/pollen/filter";
import {
  getMapWindPoint,
  mapWindAt,
  nearestPoint,
  requestWind,
  setMapWindPoint,
  subscribeWind,
} from "../src/pollen/wind";
import {
  getResolvedDate,
  getResolvedDay,
  parseDay,
  subscribeRouteTime,
} from "../src/route-time/store";
import type { PollenParams } from "../src/tiles/protocol";
import {
  paramsRequest,
  refreshSource,
  showImageOverlay,
  withinBounds,
} from "../src/tiles/source";
import manifest from "../src/tree-cover/manifest.json";
import { useCity } from "./city-context";
import { getMap } from "./map-context";

// The pollen layer, drawn by the tile worker (src/tiles/pollen.ts) from the day's flowering.

// Relative to the page, which sits at the site root.
const TILE_URL = "tiles/pollen-field/{layer}/{z}/{x}/{y}.webp";
const MAX_NATIVE_ZOOM = 14;

const map = getMap();
const current = useCity();
const cityId = $derived(current().id);

$effect(() => {
  const id = cityId;
  const city = manifest.cities.find((entry) => entry.id === id);
  const table = pollenTable(id);
  if (!city || !table) {
    return;
  }
  const colors = slotColors(table);
  loadPollenFeed(id);
  const paramsNow = (): PollenParams => {
    const date = parseDay(getResolvedDay());
    const { levels, layers } = pollenLevels(
      table,
      seasonsFor(getPollenFeed(id), date.getFullYear()),
      dayOfYear(date),
      getPollenOff(),
    );
    return {
      kind: "pollen",
      url: TILE_URL,
      maxNativeZoom: MAX_NATIVE_ZOOM,
      levels,
      colors,
      layers,
      // Only while something draws, so a quiet day's tiles don't wait on the forecast.
      wind: layers.length > 0 ? mapWindAt(getResolvedDate().getTime()) : null,
    };
  };
  const hide = showImageOverlay(
    map,
    "pollen",
    withinBounds(city.bounds, paramsRequest(paramsNow)),
    "pollen",
  );

  // The clock ticks every minute; only a new day, toggle or feed changes what is drawn.
  let drawn = JSON.stringify(paramsNow());
  const repaint = (): void => {
    const next = JSON.stringify(paramsNow());
    if (next !== drawn) {
      drawn = next;
      refreshSource("pollen");
    }
  };
  // The forecast point nearest the map's center; read once an hour at most (src/pollen/wind.ts).
  const follow = (): void => {
    const center = map.getCenter();
    setMapWindPoint(nearestPoint(center.lat, center.lng));
    requestWind(getMapWindPoint());
  };
  follow();
  map.on("moveend", follow);
  const unsubscribeWind = subscribeWind(repaint);
  const unsubscribeTime = subscribeRouteTime(() => {
    requestWind(getMapWindPoint());
    repaint();
  });
  const unsubscribeFilter = subscribePollenFilter(repaint);
  const unsubscribeFeed = subscribePollenFeed(repaint);

  return () => {
    unsubscribeTime();
    unsubscribeWind();
    map.off("moveend", follow);
    unsubscribeFilter();
    unsubscribeFeed();
    hide();
  };
});
</script>
