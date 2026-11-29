<script module lang="ts">
// Tile zoom a first location fix lands at.
const STREET_ZOOM = 16;
const FLY_MS = 800;
const FOLLOW_EASE_MS = 250;
</script>

<script lang="ts">
import { LngLat } from "maplibre-gl";
import { onMount, untrack } from "svelte";
import { CROSS_CITY_METERS } from "../../src/cities";
import { glZoom } from "../../src/map/zoom";
import { haversineMeters } from "../../src/routing/snap";
import { getMap } from "../map-context";
import type { MapTarget } from "../map-types";

interface MapControllerProps {
  target: MapTarget | null;
  following: boolean;
  userLocation: { lat: number; lng: number } | null;
  onDisengageFollow: () => void;
}

const props: MapControllerProps = $props();
const map = getMap();
let lastTargetKey = "";
let hasZoomed = false;
let wasFollowing = untrack(() => props.following);
// From a zoom's start event to the end of the move, inertia included, when the user started it.
let userZooming = false;

const farFromView = (lat: number, lng: number): boolean => {
  const center = map.getCenter();
  return haversineMeters(lat, lng, center.lat, center.lng) > CROSS_CITY_METERS;
};

// A cross-city hop is cut, since an animated crossing draws layers over open water.
const moveTo = (
  lat: number,
  lng: number,
  zoom: number,
  duration: number,
): void => {
  const center: [number, number] = [lng, lat];
  if (farFromView(lat, lng)) {
    map.jumpTo({ center, zoom });
  } else if (zoom === map.getZoom()) {
    map.easeTo({ center, duration });
  } else {
    map.flyTo({ center, zoom, duration });
  }
};

// A scroll or pinch moves the camera before its zoom start event fires, so the gesture is asked directly.
const zoomGesture = (): boolean =>
  userZooming || map.scrollZoom.isActive() || map.touchZoomRotate.isActive();

$effect(() => {
  const { target } = props;
  if (!target) {
    // Clear the key so re-selecting the same target still flies.
    lastTargetKey = "";
    return;
  }
  const key = `${target.lat},${target.lng},${target.zoom ?? ""}`;
  if (key === lastTargetKey) {
    return;
  }
  lastTargetKey = key;
  // Untracked, since the map runs its move listeners inside these calls.
  untrack(() => {
    const zoom =
      target.zoom === undefined ? map.getZoom() : glZoom(target.zoom);
    moveTo(target.lat, target.lng, zoom, FLY_MS);
  });
});

$effect(() => {
  const { following, userLocation } = props;
  const justEngaged = following && !wasFollowing;
  wasFollowing = following;
  if (!following || !userLocation) {
    return;
  }
  const { lat, lng } = userLocation;
  untrack(() => {
    if (!hasZoomed) {
      hasZoomed = true;
      moveTo(lat, lng, glZoom(STREET_ZOOM), FLY_MS);
    } else if (justEngaged) {
      moveTo(lat, lng, map.getZoom(), FLY_MS);
    } else {
      moveTo(lat, lng, map.getZoom(), FOLLOW_EASE_MS);
    }
  });
});

// While following, a zoom by scroll, pinch or double tap keeps the user in the middle.
$effect(() => {
  const { following, userLocation } = props;
  if (following && userLocation) {
    const user = new LngLat(userLocation.lng, userLocation.lat);
    map.setTransformCameraUpdate(() => (zoomGesture() ? { center: user } : {}));
  } else {
    map.setTransformCameraUpdate(null);
  }
});

// Programmatic moves fire no dragstart, so any dragstart is a real user grab. A pinch pans its
// midpoint too, often before its zoom counts as started, so two fingers are a zoom, not a grab.
onMount(() => {
  const handleDragStart = (event: { originalEvent?: Event }): void => {
    const touches =
      typeof TouchEvent !== "undefined" &&
      event.originalEvent instanceof TouchEvent
        ? event.originalEvent.touches.length
        : 0;
    if (touches < 2 && !zoomGesture()) {
      props.onDisengageFollow();
    }
  };
  // Only an input event's zoom: a fitted route or a dragged pin's pan is not held on the user.
  const handleZoomStart = (event: { originalEvent?: Event }): void => {
    if (event.originalEvent) {
      userZooming = true;
    }
  };
  const handleMoveEnd = (): void => {
    userZooming = false;
  };
  map.on("dragstart", handleDragStart);
  map.on("zoomstart", handleZoomStart);
  map.on("moveend", handleMoveEnd);
  return () => {
    map.off("dragstart", handleDragStart);
    map.off("zoomstart", handleZoomStart);
    map.off("moveend", handleMoveEnd);
    map.setTransformCameraUpdate(null);
  };
});
</script>
