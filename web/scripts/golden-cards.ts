// What the lens route cards and the route on the map make of a plan, for the apps' golden tests:
// card colors, summaries, chips, the route source's features and markers, live progress and the
// Google link. Written by golden-routes.ts beside each city's plans as <city>.cards.json; geometry
// is kept as digests (counts and coordinate sums), not paths, so the file stays small.

import {
  type CardSummary,
  cardChips,
  cardColors,
  cardLine,
  cardShares,
  ferrySummaries,
  rideSummaries,
  summaryParts,
} from "../src/lenses/cards";
import type { Lens } from "../src/lenses/lenses";
import { type RouteBand, type RouteHit, routeFeatures } from "../src/map/route";
import { lineColor } from "../src/overlays/line-colors";
import type { RouteWeights } from "../src/routing/cost";
import type { Maneuver } from "../src/routing/directions";
import {
  googleMapsTransitUrl,
  googleMapsWalkingUrl,
} from "../src/routing/google-maps";
import type { RoutingGraph } from "../src/routing/graph";
import { navProgress } from "../src/routing/nav-progress";
import type { PlanReply } from "../src/routing/protocol";
import { buildDrawing, type RouteDrawing } from "../src/routing/route-drawing";
import type { RouteResult } from "../src/routing/search";
import { haversineMeters } from "../src/routing/snap";
import type { WaypointPlan } from "../src/routing/waypoints";
import type { Subway } from "../src/subway/format";
import type { ThemeName } from "../src/theme/palette";

// As components/route-layer.svelte draws them.
const CONNECTOR_MIN_METERS = 15;
const ALT_ALPHA = 0.35;
const METERS_PER_DEGREE_LAT = 111_320;
// North of a route vertex: on it, near enough to follow it, and too far.
const PROGRESS_OFFSETS = [0, 30, 200];

type Point = { lat: number; lng: number };

function summaryOf(result: RouteResult): CardSummary {
  return {
    travelSeconds: result.travelSeconds,
    walkMeters: result.walkMeters,
    ferries: ferrySummaries(result.ferries),
    rides: rideSummaries(result.rides),
  };
}

// Within this of the vertex before, a vertex is the edge's end landing on its last stored point,
// which the engine's last-bit cosine and hypotenuse decide either way.
const SAME_VERTEX_DEGREES = 1e-9;

// Counts and sums, so a relative tolerance on them stays meaningful.
function featureDigest(
  feature: ReturnType<typeof routeFeatures>["features"][number],
): unknown {
  const lines = (
    feature.geometry.type === "MultiLineString"
      ? feature.geometry.coordinates
      : [feature.geometry.coordinates]
  ) as number[][][];
  let vertices = 0;
  let sumLng = 0;
  let sumLat = 0;
  for (const line of lines) {
    let previous: number[] | null = null;
    for (const [lng, lat] of line) {
      if (
        previous !== null &&
        Math.abs(lng - previous[0]) <= SAME_VERTEX_DEGREES &&
        Math.abs(lat - previous[1]) <= SAME_VERTEX_DEGREES
      ) {
        continue;
      }
      previous = [lng, lat];
      vertices += 1;
      sumLng += lng;
      sumLat += lat;
    }
  }
  return {
    ...feature.properties,
    lines: lines.length,
    vertices,
    sums: [sumLng, sumLat],
  };
}

/** The lens screen's drawing of a plan, as components/lenses/lenses.svelte and route-layer.svelte build it. */
function drawingRecord(
  routes: readonly RouteResult[],
  drawings: readonly RouteDrawing[],
  colors: readonly string[],
  chosen: number | null,
  asked: Point,
  theme: ThemeName,
): unknown {
  const highlighted = chosen ?? 0;
  const lines = routes
    .map((result, index) => ({
      result,
      drawing: drawings[index],
      color: colors[index],
      label: chosen === null ? String(index + 1) : "",
      selected: index === highlighted,
    }))
    .filter((_, index) => chosen === null || index === chosen);
  const bands: RouteBand[] = [...lines]
    .sort((left, right) => Number(left.selected) - Number(right.selected))
    .map((line) => ({
      steps: line.drawing.steps,
      color: line.color,
      selected: line.selected,
    }));
  const hits: RouteHit[] = lines.flatMap((line, index) =>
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
  );
  const shown = routes[highlighted];
  const snapped = shown?.dest.point ?? null;
  const connector =
    snapped &&
    haversineMeters(asked.lat, asked.lng, snapped.lat, snapped.lng) >
      CONNECTOR_MIN_METERS
      ? { from: asked, to: snapped }
      : null;
  const drawn = drawings[highlighted];
  return {
    features: routeFeatures(bands, connector, hits, theme).features.map(
      featureDigest,
    ),
    badges: lines.flatMap((line) =>
      line.label === "" || line.drawing.badge === null
        ? []
        : [
            {
              ...line.drawing.badge,
              color: line.color,
              label: line.label,
              opacity: line.selected ? 1 : ALT_ALPHA,
            },
          ],
    ),
    stations: (drawn?.stations ?? []).map((station) => ({
      lat: station.lat,
      lng: station.lng,
      color: lineColor(station.color, theme),
    })),
    changes: drawn?.changes ?? [],
  };
}

function progressRecord(
  result: RouteResult,
  directions: Maneuver[],
): unknown[] {
  const { lats, lngs } = result.path;
  if (lats.length === 0) {
    return [];
  }
  const vertex = Math.floor(lats.length / 2);
  return PROGRESS_OFFSETS.map((meters) => {
    const at = {
      lat: lats[vertex] + meters / METERS_PER_DEGREE_LAT,
      lng: lngs[vertex],
    };
    const progress = navProgress(result, directions, at);
    return {
      at,
      progress:
        progress === null
          ? null
          : {
              currentManeuver: progress.currentManeuver,
              nextManeuver: progress.nextManeuver,
              distanceToNextMeters: progress.distanceToNextMeters,
              alongMeters: progress.alongMeters,
            },
    };
  });
}

/** One plan's cards, drawings, progress and Google link. */
export function cardsRecord(
  graph: RoutingGraph,
  tracks: Subway | null,
  lens: Lens,
  weights: RouteWeights,
  reply: PlanReply,
  asked: { from: Point; to: Point },
  firstDirections: Maneuver[] | null,
  firstWaypoints: WaypointPlan | null,
): Record<string, unknown> {
  const routes = reply.routes.map((route) => route.result);
  const colors = cardColors(lens, reply.routes);
  const chips = cardChips(weights, routes.map(cardShares));
  const drawings = routes.map((result) => buildDrawing(graph, result, tracks));
  const first = routes[0];
  let google: string | null = null;
  if (first !== undefined && firstWaypoints !== null) {
    google =
      first.rides.length > 0
        ? googleMapsTransitUrl(asked.from, asked.to)
        : googleMapsWalkingUrl(asked.from, asked.to, firstWaypoints.waypoints);
  }
  const drawn: Record<string, unknown> = {};
  for (const theme of ["light", "dark"] as const) {
    for (const chosen of [null, 0]) {
      drawn[`${theme}:${chosen ?? "none"}`] =
        routes.length === 0 || (chosen !== null && chosen >= routes.length)
          ? null
          : drawingRecord(routes, drawings, colors, chosen, asked.to, theme);
    }
  }
  return {
    lens: lens.id,
    colors,
    cards: routes.map((result, index) => {
      const summary = summaryOf(result);
      return {
        summary,
        shares: cardShares(result),
        parts: summaryParts(summary),
        line: cardLine(summary),
        chips: chips[index],
      };
    }),
    drawings: drawn,
    progress:
      first !== undefined && firstDirections !== null
        ? progressRecord(first, firstDirections)
        : [],
    google,
  };
}
