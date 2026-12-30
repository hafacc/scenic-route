<script module lang="ts">
import type { GeoJSONSource, MapLayerMouseEvent } from "maplibre-gl";
import { LngLatBounds } from "maplibre-gl";
import { onMount, untrack } from "svelte";
import { CROSS_CITY_METERS } from "../src/cities";
import {
  ROUTE_COLOR,
  ROUTE_HIT_LAYER,
  ROUTE_SOURCE,
  type RouteBand,
  type RouteHit,
  routeFeatures,
} from "../src/map/route";
import { lineColor } from "../src/overlays/line-colors";
import type { RoutingGraph } from "../src/routing/graph";
import { buildDrawing, type RouteDrawing } from "../src/routing/route-drawing";
import type { RouteResult } from "../src/routing/search";
import { haversineMeters } from "../src/routing/snap";
import type { Subway } from "../src/subway/format";
import { loadSubwayTracks } from "../src/subway/tracks";
import { useCity } from "./city-context";
import Marker from "./map/marker.svelte";
import { getMap } from "./map-context";
import { destIcon, type MarkerIcon, startIcon } from "./map-icons";
import type { RouteLine } from "./map-types";
import { useMapTheme } from "./use-map-theme.svelte";

// px from the viewport edge; the map pans to hold a dragged endpoint there.
const DRAG_AUTOPAN_PADDING: [number, number] = [80, 80];
const CONNECTOR_MIN_METERS = 15;
// A full-strength badge over a faint line would read as highlighted.
const ALT_ALPHA = 0.35;
// px around the route when it is framed: sides, then top and bottom.
const FRAME_PADDING = { left: 64, right: 64, top: 96, bottom: 96 };

function badgeIcon(line: RouteLine): MarkerIcon {
  const opacity = line.selected && !line.dimmed ? 1 : ALT_ALPHA;
  return {
    className: "",
    html: `<span class="scenic-route-badge" style="background:${line.color};opacity:${opacity}">${line.label}</span>`,
    size: [22, 22],
    anchor: [11, 11],
  };
}

// Minted per color, not per stop: a trip calls at two or three and they all look the same.
const stationIcons = new Map<string, MarkerIcon>();
function stationIcon(color: string): MarkerIcon {
  const cached = stationIcons.get(color);
  if (cached) {
    return cached;
  }
  const icon: MarkerIcon = {
    className: "",
    html: `<span class="scenic-station-dot" style="border-color:${color}"></span>`,
    size: [12, 12],
    anchor: [6, 6],
  };
  stationIcons.set(color, icon);
  return icon;
}

// Two opposed arrows on the route's slate, so a change reads apart from the line-colored stops.
const changeIcon: MarkerIcon = {
  className: "",
  html:
    '<span class="scenic-change-dot"><svg viewBox="0 0 16 16" width="10" height="10" aria-hidden="true">' +
    '<path d="M2 5h10M9 2l3 3-3 3M14 11H4M7 8l-3 3 3 3" fill="none" stroke="#ffffff" stroke-width="1.8"' +
    ' stroke-linecap="round" stroke-linejoin="round"/></svg></span>',
  size: [16, 16],
  anchor: [8, 8],
};

function routeBounds(result: RouteResult): LngLatBounds {
  const { lats, lngs } = result.path;
  const bounds = new LngLatBounds([lngs[0], lats[0]], [lngs[0], lats[0]]);
  for (let vertex = 1; vertex < lats.length; vertex++) {
    bounds.extend([lngs[vertex], lats[vertex]]);
  }
  return bounds;
}
</script>

<script lang="ts">
interface RouteLayerProps {
  result: RouteResult | null;
  // Handed down, since the result lands before a city switch's new graph.
  graph: RoutingGraph | null;
  // Empty leaves `result` as the only line (Explorer's map).
  lines?: readonly RouteLine[];
  onSelectLine?: (index: number) => void;
  onHoverLine?: (index: number | null) => void;
  dest: { lat: number; lng: number } | null;
  // null keeps the green teardrop.
  markerColor: string | null;
  start: { lat: number; lng: number } | null;
  dragging: boolean;
  // Arrived from a shared link with its own camera, so the landing route doesn't reframe it away.
  preframedDest: { lat: number; lng: number } | null;
  // The destination `result` was asked for, which trails `dest` while a new search runs.
  routedTo: { lat: number; lng: number } | null;
  onDisengageFollow: () => void;
  // Each frame of a drag: re-routes without reverse-geocoding.
  onEndpointDragMove: (
    which: "start" | "dest",
    lat: number,
    lng: number,
  ) => void;
  // On drop: settles that end and reverse-geocodes its label.
  onEndpointDrag: (which: "start" | "dest", lat: number, lng: number) => void;
}

const {
  result,
  graph,
  markerColor,
  lines,
  onSelectLine,
  onHoverLine,
  dest,
  start,
  dragging,
  preframedDest,
  routedTo,
  onDisengageFollow,
  onEndpointDragMove,
  onEndpointDrag,
}: RouteLayerProps = $props();
const map = getMap();
const current = useCity();
const theme = useMapTheme();
const cityId = $derived(current().id);
const dropped = $derived(destIcon(markerColor));
// Fetched once the graph has rail; until the shapes land, a ride draws as the graph's chord.
let loaded = $state.raw<{ city: string; subway: Subway } | null>(null);
const rail = $derived((graph?.boardEdges.length ?? 0) > 0);
$effect(() => {
  // Held, so a late answer is filed under the city that asked.
  const requested = cityId;
  if (!rail) {
    return;
  }
  let live = true;
  loadSubwayTracks(requested)
    .then((subway) => {
      if (live) {
        loaded = { city: requested, subway };
      }
    })
    .catch((error: unknown) => {
      console.warn("subway tracks", error);
    });
  return () => {
    live = false;
  };
});
// Held by city, so a switch draws chords rather than the last city's track.
const tracks = $derived(loaded?.city === cityId ? loaded.subway : null);
// A slider recompute keeps the dest object's identity, so only a new destination reframes.
let framedDest: { lat: number; lng: number } | null = untrack(
  () => preframedDest,
);

// Keyed on the route, since a card tap passes a new `lines` array of the same routes.
const badges = new WeakMap<RouteResult, { key: string; icon: MarkerIcon }>();
const badgeIconFor = (line: RouteLine): MarkerIcon => {
  const key = `${line.color} ${line.label} ${line.dimmed ?? false} ${line.selected}`;
  const cached = badges.get(line.result);
  if (cached?.key === key) {
    return cached.icon;
  } else {
    const icon = badgeIcon(line);
    badges.set(line.result, { key, icon });
    return icon;
  }
};
// Thrown away when the track arrives, the one change to a route's look without a new route.
let drawings: {
  tracks: Subway | null;
  cache: WeakMap<RouteResult, RouteDrawing>;
} = { tracks: null, cache: new WeakMap() };
const drawingFor = (
  routeGraph: RoutingGraph,
  route: RouteResult,
): RouteDrawing => {
  if (drawings.tracks !== tracks) {
    drawings = { tracks, cache: new WeakMap() };
  }
  const cached = drawings.cache.get(route);
  if (cached) {
    return cached;
  }
  const fresh = buildDrawing(routeGraph, route, tracks);
  drawings.cache.set(route, fresh);
  return fresh;
};

const badgeFor = (line: RouteLine): { lat: number; lng: number } | null => {
  if (line.label === "") {
    return null;
  }
  return graph ? drawingFor(graph, line.result).badge : null;
};

const bands = $derived.by((): RouteBand[] => {
  if (!graph) {
    return [];
  } else if (lines && lines.length > 0) {
    return [...lines]
      .sort((left, right) => Number(left.selected) - Number(right.selected))
      .map((line) => ({
        steps: drawingFor(graph, line.result).steps,
        color: line.color,
        selected: line.selected && !line.dimmed,
      }));
  } else if (result) {
    return [
      {
        steps: drawingFor(graph, result).steps,
        color: ROUTE_COLOR,
        selected: true,
      },
    ];
  } else {
    return [];
  }
});

const hits = $derived(
  (lines ?? []).flatMap((line, index): RouteHit[] =>
    line.selected
      ? []
      : [
          {
            lats: line.result.path.lats,
            lngs: line.result.path.lngs,
            index,
            color: line.color,
          },
        ],
  ),
);

// Only the chosen or hovered line gets station dots, since an alternative's are noise.
const drawn = $derived.by((): Pick<RouteDrawing, "stations" | "changes"> => {
  const highlighted = lines?.find((line) => line.selected)?.result ?? result;
  return graph && highlighted
    ? drawingFor(graph, highlighted)
    : { stations: [], changes: [] };
});

const snappedDest = $derived(result?.dest.point ?? null);
const connector = $derived(
  dest &&
    snappedDest &&
    haversineMeters(dest.lat, dest.lng, snappedDest.lat, snappedDest.lng) >
      CONNECTOR_MIN_METERS
    ? { from: dest, to: snappedDest }
    : null,
);

$effect(() => {
  map
    .getSource<GeoJSONSource>(ROUTE_SOURCE)
    ?.setData(routeFeatures(bands, connector, hits, theme.current));
});

onMount(() => {
  const clicked = (event: MapLayerMouseEvent): void => {
    const index = event.features?.[0]?.properties.index;
    if (typeof index === "number") {
      onSelectLine?.(index);
    }
  };
  let hovered: number | null = null;
  const moved = (event: MapLayerMouseEvent): void => {
    const index = event.features?.[0]?.properties.index;
    if (typeof index === "number" && index !== hovered) {
      hovered = index;
      map.getContainer().classList.add("scenic-route-hover");
      onHoverLine?.(index);
    }
  };
  const left = (): void => {
    hovered = null;
    map.getContainer().classList.remove("scenic-route-hover");
    onHoverLine?.(null);
  };
  map.on("click", ROUTE_HIT_LAYER, clicked);
  map.on("mousemove", ROUTE_HIT_LAYER, moved);
  map.on("mouseleave", ROUTE_HIT_LAYER, left);
  return () => {
    map.off("click", ROUTE_HIT_LAYER, clicked);
    map.off("mousemove", ROUTE_HIT_LAYER, moved);
    map.off("mouseleave", ROUTE_HIT_LAYER, left);
    map.getContainer().classList.remove("scenic-route-hover");
    map
      .getSource<GeoJSONSource>(ROUTE_SOURCE)
      ?.setData({ type: "FeatureCollection", features: [] });
  };
});

// While dragging, a programmatic view change desyncs the pin from the cursor.
$effect(() => {
  if (!dest) {
    // Cleared, so the next destination reframes even if it lands on the same coordinates.
    framedDest = null;
    return;
  }
  if (!result) {
    return;
  }
  if (dragging) {
    framedDest = dest;
    return;
  }
  if (
    framedDest &&
    framedDest.lat === dest.lat &&
    framedDest.lng === dest.lng
  ) {
    return;
  }
  // The route still drawn answers the last destination; this one's is framed when it lands.
  if (!routedTo || routedTo.lat !== dest.lat || routedTo.lng !== dest.lng) {
    return;
  }
  framedDest = dest;
  const bounds = routeBounds(result);
  // Untracked, since the map runs its move listeners inside these calls.
  untrack(() => {
    const middle = bounds.getCenter();
    const center = map.getCenter();
    // Cut to another city, since an animated crossing draws this layer over open water.
    const far =
      haversineMeters(middle.lat, middle.lng, center.lat, center.lng) >
      CROSS_CITY_METERS;
    // First, so following lets go of the view before the frame moves it.
    onDisengageFollow();
    map.fitBounds(bounds, { padding: FRAME_PADDING, animate: !far });
  });
});

const dragHandlers = (which: "start" | "dest") => ({
  onDrag: (lat: number, lng: number) => {
    onEndpointDragMove(which, lat, lng);
  },
  onDragEnd: (lat: number, lng: number) => {
    onEndpointDrag(which, lat, lng);
  },
});
const startDrag = dragHandlers("start");
const destDrag = dragHandlers("dest");
</script>

{#snippet badgeMark(
  line: RouteLine,
  index: number,
  badge: { lat: number; lng: number } | null,
)}
  {#if badge}
    <Marker
      position={badge}
      icon={badgeIconFor(line)}
      zIndexOffset={line.selected ? 900 : 800}
      onClick={() => onSelectLine?.(index)}
      stopClick
    />
  {/if}
{/snippet}

{#each lines ?? [] as line, index}
  {@render badgeMark(line, index, badgeFor(line))}
{/each}
{#each drawn.stations as station}
  <!-- Under the route badge, over map marks. -->
  <Marker
    position={station}
    icon={stationIcon(lineColor(station.color, theme.current))}
    zIndexOffset={850}
    interactive={false}
  />
{/each}
{#each drawn.changes as change}
  <!-- Over the two platforms' dots it sits between. -->
  <Marker
    position={change}
    icon={changeIcon}
    zIndexOffset={860}
    interactive={false}
  />
{/each}
{#if start}
  <!-- zIndexOffset: above the route badges and dots; only the live-location marker sits higher. -->
  <Marker
    position={start}
    icon={startIcon}
    draggable
    stopClick
    autoPan
    autoPanPadding={DRAG_AUTOPAN_PADDING}
    zIndexOffset={1000}
    onDrag={startDrag.onDrag}
    onDragEnd={startDrag.onDragEnd}
  />
{/if}
{#if dest}
  <Marker
    position={dest}
    icon={dropped}
    draggable
    stopClick
    autoPan
    autoPanPadding={DRAG_AUTOPAN_PADDING}
    onDrag={destDrag.onDrag}
    onDragEnd={destDrag.onDragEnd}
  />
{/if}
