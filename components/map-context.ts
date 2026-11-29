// The MapLibre map, handed down through context.
import type { Map as MapLibreMap } from "maplibre-gl";
import { createContext } from "svelte";

const [mapGetter, setMapGetter] = createContext<() => MapLibreMap | null>();

/** Hand down a getter, since the map exists only after its container mounts; layers render once it does. */
export function setMap(map: () => MapLibreMap | null): void {
  setMapGetter(map);
}

/** The map; called while a layer component initializes, which is always after the map exists. */
export function getMap(): MapLibreMap {
  const map = mapGetter()();
  if (map === null) {
    throw new Error("getMap() ran before the map was created");
  }
  return map;
}
