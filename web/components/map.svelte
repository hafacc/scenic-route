<script module lang="ts">
import {
  AttributionControl,
  Map as MapLibreMap,
  setWorkerUrl,
} from "maplibre-gl";
import workerUrl from "maplibre-gl/dist/maplibre-gl-worker.mjs?worker&url";
import "maplibre-gl/dist/maplibre-gl.css";
import { onMount, untrack } from "svelte";
import { CITY_ZOOM, type City, type CityBounds } from "../src/cities";
import { MAX_TILE_ZOOM, mapStyle } from "../src/map/style";
import { glZoom } from "../src/map/zoom";
import { OVERLAYS, type OverlayId } from "../src/overlays/registry";
import type { Pin, PinDraft } from "../src/pin";
import type { RoutingGraph } from "../src/routing/graph";
import type { RouteResult } from "../src/routing/search";
import { tileRatio } from "../src/tiles/raster";
import { registerScenicProtocol } from "../src/tiles/source";
import type { Camera } from "../src/url-state";
import Basemap from "./basemap.svelte";
import LazyLayer from "./lazy-layer.svelte";
import CameraWatcher from "./map/camera-watcher.svelte";
import MapController from "./map/map-controller.svelte";
import Marker from "./map/marker.svelte";
import PickCatcher from "./map/pick-catcher.svelte";
import PickCursor from "./map/pick-cursor.svelte";
import { setMap } from "./map-context";
import { draftIcon, savedIcon, searchIcon, userIcon } from "./map-icons";
import type { MapTarget, RouteLine, SearchPin } from "./map-types";
import { OVERLAY_VIEWS } from "./overlay-views";
import RouteLayer from "./route-layer.svelte";
import { useMapTheme } from "./use-map-theme.svelte";

// A same-origin script, never a blob, so the service worker sees the basemap tiles it fetches.
setWorkerUrl(workerUrl);
registerScenicProtocol();

// Two levels, not the default five: a wash tile is a ~1.4 MB texture.
const TILE_CACHE_LEVELS = 2;

// px from the viewport edge, as for a dragged endpoint.
const SEARCH_PIN_AUTOPAN: [number, number] = [80, 80];

function summarizePin(pin: Pin): string {
  const note = pin.text.trim();
  if (note) {
    return note;
  }
  return pin.address;
}
</script>

<script lang="ts">
interface MapViewProps {
  city: City;
  pins: Pin[];
  draft: PinDraft | null;
  target: MapTarget | null;
  userLocation: { lat: number; lng: number } | null;
  following: boolean;
  activeOverlays: ReadonlySet<OverlayId>;
  routeResult: RouteResult | null;
  routeGraph: RoutingGraph | null;
  routeLines: readonly RouteLine[] | undefined;
  onSelectLine: ((index: number) => void) | undefined;
  onHoverLine: ((index: number | null) => void) | undefined;
  routeDest: { lat: number; lng: number } | null;
  routeStart: { lat: number; lng: number } | null;
  searchPin: SearchPin | null;
  // null keeps the app's green.
  markerColor: string | null;
  // A field has armed the next tap to set its point; nothing else makes a tap place anything.
  picking: boolean;
  dragging: boolean;
  initialCamera: Camera | null;
  preframedDest: { lat: number; lng: number } | null;
  routedTo: { lat: number; lng: number } | null;
  // The visible bounds pick the active city when only one is on screen.
  onCamera: (camera: Camera, view: CityBounds) => void;
  onBasemapLost: (lost: boolean) => void;
  onMapPick: (lat: number, lng: number) => void;
  onDisengageFollow: () => void;
  onEndpointDragMove: (
    which: "start" | "dest",
    lat: number,
    lng: number,
  ) => void;
  onEndpointDrag: (which: "start" | "dest", lat: number, lng: number) => void;
  // The same as tapping the map elsewhere: it renames the place.
  onSearchPinDrag: (lat: number, lng: number) => void;
  onPinSelect: (pin: Pin) => void;
}

const {
  onBasemapLost,
  city,
  pins,
  draft,
  target,
  userLocation,
  following,
  activeOverlays,
  routeResult,
  routeGraph,
  routeLines,
  onSelectLine,
  onHoverLine,
  routeDest,
  routeStart,
  searchPin,
  onSearchPinDrag,
  markerColor,
  picking,
  dragging,
  initialCamera,
  preframedDest,
  routedTo,
  onCamera,
  onMapPick,
  onDisengageFollow,
  onEndpointDragMove,
  onEndpointDrag,
  onPinSelect,
}: MapViewProps = $props();
// Rebuilt on a theme flip, since an existing icon keeps its old gradient.
const theme = useMapTheme();
const searchMarker = $derived(searchIcon(theme.current, markerColor));
// The theme the style is built with, read once, so the basemap flips from what the map really drew.
const styleTheme = untrack(() => theme.current);

let container: HTMLDivElement;
let map = $state.raw<MapLibreMap | null>(null);
setMap(() => map);

// Android shrinks the page for its keyboard, which would recenter the map, so the map keeps its
// height and the keyboard covers it.
const touch = matchMedia("(pointer: coarse)").matches;
let pageWidth = window.innerWidth;
let pageHeight = window.innerHeight;
let heldHeight = $state.raw<number | null>(null);
const holdHeight = (): void => {
  const shrank =
    window.innerWidth === pageWidth && window.innerHeight < pageHeight;
  // Picking a result drops the focus before the keyboard has gone.
  const typing =
    heldHeight !== null ||
    document.activeElement?.matches("input, textarea") === true;
  if (touch && shrank && typing) {
    heldHeight = pageHeight;
  } else {
    pageWidth = window.innerWidth;
    pageHeight = window.innerHeight;
    heldHeight = null;
  }
};

// Built once, on the city it mounts with; the view is set before any layer mounts.
onMount(() => {
  const created = new MapLibreMap({
    container,
    style: mapStyle(styleTheme),
    center: [city.center.lng, city.center.lat],
    zoom: glZoom(CITY_ZOOM),
    maxZoom: glZoom(MAX_TILE_ZOOM),
    // North-up and flat.
    dragRotate: false,
    pitchWithRotate: false,
    touchPitch: false,
    maxPitch: 0,
    // The full source list lives in About; the corner carries only the basemap credit.
    attributionControl: false,
    // The service worker decides freshness.
    refreshExpiredTiles: false,
    maxTileCacheZoomLevels: TILE_CACHE_LEVELS,
    pixelRatio: tileRatio(),
  });
  created.touchZoomRotate.disableRotation();
  created.keyboard.disableRotation();
  created.addControl(new AttributionControl({ compact: false }));
  if (import.meta.env.DEV) {
    (window as unknown as { __map?: MapLibreMap }).__map = created;
  }
  // Layers set their visibility as they mount, which needs the style in place.
  created.once("style.load", () => {
    map = created;
  });
  return () => {
    created.remove();
  };
});
</script>

<svelte:window onresize={holdHeight} />

<!-- Isolated, so no marker is drawn over the panels and dialogs. -->
<div
  class="isolate h-full w-full"
  style:height={heldHeight === null ? null : `${heldHeight}px`}
  bind:this={container}
></div>
{#if map}
  <Basemap {styleTheme} onLost={onBasemapLost} />
  {#each OVERLAYS.filter((overlay) =>
    activeOverlays.has(overlay.id),
  ) as overlay (overlay.id)}
    {#each OVERLAY_VIEWS[overlay.id].layers as view}
      <LazyLayer overlay={overlay.id} {view} />
    {/each}
  {/each}
  <CameraWatcher initial={initialCamera} {onCamera} />
  <MapController {target} {following} {userLocation} {onDisengageFollow} />
  <RouteLayer
    result={routeResult}
    graph={routeGraph}
    {markerColor}
    lines={routeLines}
    {onSelectLine}
    {onHoverLine}
    dest={routeDest}
    start={routeStart}
    {dragging}
    {preframedDest}
    {routedTo}
    {onDisengageFollow}
    {onEndpointDragMove}
    {onEndpointDrag}
  />
  <PickCursor {picking} />
  {#if picking}
    <PickCatcher {onMapPick} />
  {/if}
  {#each pins as pin (pin.id)}
    <Marker
      position={pin}
      icon={savedIcon}
      onClick={() => onPinSelect(pin)}
      stopClick
      tooltip={summarizePin(pin)}
    />
  {/each}
  {#if userLocation}
    <!-- Above every map mark; taps pass through so the start pin under it stays draggable. -->
    <Marker
      position={userLocation}
      icon={userIcon}
      zIndexOffset={10000}
      interactive={false}
    />
  {/if}
  {#if draft}
    <Marker position={draft} icon={draftIcon} />
  {/if}
  {#if searchPin}
    <!-- Its taps reach the map, which hands an armed pick tap on it to the field. -->
    <Marker
      position={searchPin}
      icon={searchMarker}
      draggable
      autoPan
      autoPanPadding={SEARCH_PIN_AUTOPAN}
      onDragEnd={onSearchPinDrag}
    />
  {/if}
{/if}
