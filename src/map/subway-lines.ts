import type { FeatureCollection, LineString } from "geojson";
import type { LayerSpecification } from "maplibre-gl";
import { fetchData } from "../data/url";
import { lineColor } from "../overlays/line-colors";
import { decodeSubway, mergeStations, type Subway } from "../subway/format";
import type { ThemeName } from "../theme/palette";
import { laneRibbons } from "../tiles/polylines";
import { splinePath } from "../tiles/spline";
import {
  densifyLanes,
  type LaneSpacing,
  laneFeatures,
  laneOffset,
  ribbonSense,
} from "./lanes";
import { glZoom } from "./zoom";

// Subway lines in lanes: the ferries' machinery, but trunks are narrower and more shared.

/** The subway lines' GeoJSON source and layer. */
export const SUBWAY_LINES = "subway";

const LINES_MIN_ZOOM = 10;
const LINE_WIDTH_PX = 2;
// Wider than the ferries' 2.5 px: a 0.5 px gap between 2 px strokes merges a four-route stack.
const SUBWAY_LANES: LaneSpacing = { spacingPx: 3, fullZoom: 15 };
// Wider than one trunk's two tracks, narrower than the ~80 m to a parallel avenue's line.
const TRUNK_CELL_M = 40;
// Under the ~700 m between stations, and ~5x the 46.6 m vertex spacing so a shift is a diagonal.
const LANE_BLEND_M = 250;
// About 25 steps to a blend, so each sideways step is a tenth of a pixel.
const STEP_M = LANE_BLEND_M / 25;

// Colors a line whose route the file doesn't name.
const NEUTRAL_COLOR = "#334155"; // slate-700

/** The properties a subway line feature carries: its route's color per theme and its lane. */
interface SubwayLineProperties {
  "color-light": string;
  "color-dark": string;
}

/** A feed's lines as lane features: each splined in ground units, then cut by lane. */
export function subwayLineFeatures({
  routes,
  lines,
  stations,
}: Subway): FeatureCollection<LineString, SubwayLineProperties> {
  // Lanes are measured at the middle latitude of the stations as the map shows them.
  const merged = mergeStations(stations);
  const latitude = merged.length
    ? merged[Math.floor(merged.length / 2)].lat
    : 0;
  const ribbons = laneRibbons(lines, {
    cellMeters: TRUNK_CELL_M,
    blendMeters: LANE_BLEND_M,
    latitude,
  });
  const features = lines.flatMap(({ lngs, lats, route }, index) => {
    const { lanes, normalX, normalY } = ribbons[index];
    const color = routes[route]?.color ?? NEUTRAL_COLOR;
    const path = densifyLanes(lngs, lats, lanes, {
      shape: splinePath,
      zoom: SUBWAY_LANES.fullZoom,
      cellMeters: TRUNK_CELL_M,
      stepMeters: STEP_M,
      latitude,
    });
    return laneFeatures(path, ribbonSense(lngs, lats, normalX, normalY), {
      "color-light": lineColor(color, "light"),
      "color-dark": lineColor(color, "dark"),
    });
  });
  return { type: "FeatureCollection", features };
}

/** The subway lines' layer, under the stations. */
export function subwayLineLayer(theme: ThemeName): LayerSpecification {
  return {
    id: SUBWAY_LINES,
    type: "line",
    source: SUBWAY_LINES,
    minzoom: glZoom(LINES_MIN_ZOOM),
    layout: {
      visibility: "none",
      "line-cap": "round",
      "line-join": "round",
    },
    paint: {
      "line-color": ["get", `color-${theme}`],
      "line-width": LINE_WIDTH_PX,
      "line-offset": laneOffset(SUBWAY_LANES),
    },
  };
}

const loaded = new Map<string, Promise<Subway>>();

/** Fetch and decode a subway blob, once per URL while it keeps succeeding; lines and stations share it. */
export function loadSubway(url: string): Promise<Subway> {
  const pending = loaded.get(url);
  if (pending) {
    return pending;
  } else {
    const request = fetchData(url)
      .then(async (response) => {
        if (!response.ok) {
          throw new Error(`${url}: ${response.status} ${response.statusText}`);
        }
        return decodeSubway(await response.arrayBuffer());
      })
      .catch((error: unknown) => {
        loaded.delete(url);
        throw error;
      });
    loaded.set(url, request);
    return request;
  }
}
