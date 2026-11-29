<script module lang="ts">
// px per frame the map pans while a dragged marker is held near the edge, as Leaflet's autoPan did.
const AUTO_PAN_STEP = 10;
// px between a tooltip's tip and the point it names.
const TOOLTIP_GAP = 8;
// On the root while a marker is dragged; app.css lets pointer events through the panels meanwhile.
const DRAGGING_CLASS = "scenic-marker-dragging";
</script>

<script lang="ts">
import { Marker } from "maplibre-gl";
import { onMount, untrack } from "svelte";
import { getMap } from "../map-context";
import type { MarkerIcon } from "../map-icons";

// A map marker made of our own markup, with an optional hover tooltip.
interface Props {
  position: { lat: number; lng: number };
  icon: MarkerIcon;
  // Stacks over markers with a lower one.
  zIndexOffset?: number;
  // false lets taps pass through to whatever is under it.
  interactive?: boolean;
  draggable?: boolean;
  // While dragged near the edge, the map pans to keep the marker this far in (px).
  autoPan?: boolean;
  autoPanPadding?: [number, number];
  onClick?: () => void;
  // A tap on it never reaches the map underneath.
  stopClick?: boolean;
  onDrag?: (lat: number, lng: number) => void;
  onDragEnd?: (lat: number, lng: number) => void;
  tooltip?: string;
}

const {
  position,
  icon,
  zIndexOffset,
  interactive = true,
  draggable = false,
  autoPan = false,
  autoPanPadding = [80, 80],
  onClick,
  stopClick = false,
  onDrag,
  onDragEnd,
  tooltip,
}: Props = $props();
const map = getMap();

// MapLibre writes `transform` on the element it is given, so the icon's own effects go on a child.
const holder = document.createElement("div");
const face = document.createElement("div");
const tip = document.createElement("div");
tip.className = "scenic-tooltip";
holder.append(face);

const marker = untrack(
  () =>
    new Marker({
      element: holder,
      anchor: "top-left",
      draggable,
    }),
);
let placed = untrack(() => position);
marker.setLngLat([placed.lng, placed.lat]);

$effect(() => {
  const next = position;
  // The same place in a new object (a relabel) would pull a marker mid-drag back to its drop.
  if (next.lat !== placed.lat || next.lng !== placed.lng) {
    placed = next;
    marker.setLngLat([next.lng, next.lat]);
  }
});

$effect(() => {
  const [width, height] = icon.size;
  const [anchorX, anchorY] = icon.anchor;
  face.className = icon.className;
  face.innerHTML = icon.html;
  face.style.width = `${width}px`;
  face.style.height = `${height}px`;
  marker.setOffset([-anchorX, -anchorY]);
  const [tipX, tipY] = icon.tooltipAnchor ?? [0, 0];
  tip.style.left = `${anchorX + tipX}px`;
  tip.style.top = `${anchorY + tipY - TOOLTIP_GAP}px`;
});

$effect(() => {
  holder.style.zIndex = String(zIndexOffset ?? 0);
});

$effect(() => {
  holder.style.pointerEvents = interactive ? "" : "none";
});

$effect(() => {
  marker.setDraggable(draggable);
});

$effect(() => {
  if (tooltip === undefined) {
    tip.remove();
  } else {
    tip.textContent = tooltip;
    holder.append(tip);
  }
});

let panFrame = 0;

// Keeps the marker under the pointer while the map slides beneath it.
const panStep = (): void => {
  panFrame = 0;
  const point = map.project(marker.getLngLat());
  const container = map.getContainer();
  const [padX, padY] = autoPanPadding;
  let deltaX = 0;
  let deltaY = 0;
  if (point.x < padX) {
    deltaX = -AUTO_PAN_STEP;
  } else if (point.x > container.clientWidth - padX) {
    deltaX = AUTO_PAN_STEP;
  }
  if (point.y < padY) {
    deltaY = -AUTO_PAN_STEP;
  } else if (point.y > container.clientHeight - padY) {
    deltaY = AUTO_PAN_STEP;
  }
  if (deltaX !== 0 || deltaY !== 0) {
    map.panBy([deltaX, deltaY], { duration: 0 });
    const { lat, lng } = map.unproject(point);
    marker.setLngLat([lng, lat]);
    onDrag?.(lat, lng);
    panFrame = requestAnimationFrame(panStep);
  }
};

const lifted = (): void => {
  document.documentElement.classList.add(DRAGGING_CLASS);
};

const dragged = (): void => {
  const { lat, lng } = marker.getLngLat();
  onDrag?.(lat, lng);
  if (autoPan && panFrame === 0) {
    panFrame = requestAnimationFrame(panStep);
  }
};

const dropped = (): void => {
  document.documentElement.classList.remove(DRAGGING_CLASS);
  cancelAnimationFrame(panFrame);
  panFrame = 0;
  const { lat, lng } = marker.getLngLat();
  placed = { lat, lng };
  onDragEnd?.(lat, lng);
};

const clicked = (event: MouseEvent): void => {
  if (stopClick) {
    event.stopPropagation();
  }
  onClick?.();
};

onMount(() => {
  marker.on("dragstart", lifted);
  marker.on("drag", dragged);
  marker.on("dragend", dropped);
  holder.addEventListener("click", clicked);
  marker.addTo(map);
  return () => {
    document.documentElement.classList.remove(DRAGGING_CLASS);
    cancelAnimationFrame(panFrame);
    holder.removeEventListener("click", clicked);
    marker.remove();
  };
});
</script>
