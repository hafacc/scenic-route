import { fetchData } from "../data/url";
import { lineColor } from "../overlays/line-colors";
import { decodeSubway, mergeStations } from "../subway/format";
import { pixelsToDegrees, projectX, projectY, unproject } from "./mercator";
import {
  bucketize,
  laneRibbons,
  laneSpacingPx,
  type Polyline,
  widestLane,
} from "./polylines";
import type { SubwayParams, TileCoords } from "./protocol";
import type { TileRenderer } from "./renderer";
import { splinePath } from "./spline";
import { themeName } from "./theme";

// The ferry layer's machinery, but subway trunks are narrower and more shared, so lanes count over 40 m.

const TILE_SIZE = 256;
const CELL_DEG = 0.01; // ~1.1 km; a line is filed under every cell its bounding box spans
const LINE_WIDTH_PX = 2;

// Wider than the ferries' 2.5 px: a 0.5 px gap between 2 px strokes merges a four-route stack.
const LANE_SPACING_PX = 3;
const LANE_FULL_ZOOM = 15;

// Wider than one trunk's two tracks, narrower than the ~80 m to a parallel avenue's line.
const TRUNK_CELL_M = 40;
// Under the ~700 m between stations, and ~5× the 46.6 m vertex spacing so a shift is a diagonal.
const LANE_BLEND_M = 250;

// Colors a line whose route the file doesn't name.
const NEUTRAL_COLOR = "#334155"; // slate-700

interface DrawnLine extends Polyline {
  color: string;
  lanes: Float64Array; // per vertex, in lane widths, from laneTracks

  // Unit normals per vertex, in projected space, so the lane is a screen offset at draw time.
  normalX: Float64Array;
  normalY: Float64Array;
}

interface Subway {
  lines: DrawnLine[];
  // Line indices by `${cellX},${cellY}` over each line's bounding box.
  buckets: Map<string, number[]>;
  // In lane widths, so a tile widens its query by the farthest a line is drawn off its vertices.
  widestLane: number;
}

export function decodeSubwayTiles(buffer: ArrayBuffer): Subway {
  const { routes, lines, stations: records } = decodeSubway(buffer);
  // Lanes are measured at the middle latitude of the stations as the map shows them.
  const stations = mergeStations(records);
  const midLat = stations.length
    ? stations[Math.floor(stations.length / 2)].lat
    : 0;
  const ribbons = laneRibbons(lines, {
    cellMeters: TRUNK_CELL_M,
    blendMeters: LANE_BLEND_M,
    latitude: midLat,
  });

  const drawn = lines.map(({ lngs, lats, route }, index) => ({
    lngs,
    lats,
    color: routes[route]?.color ?? NEUTRAL_COLOR,
    ...ribbons[index],
  }));

  return {
    lines: drawn,
    buckets: bucketize(drawn, CELL_DEG),
    widestLane: widestLane(ribbons),
  };
}

const loaded = new Map<string, Promise<Subway>>();

function loadSubway({ url }: SubwayParams): Promise<Subway> {
  const pending = loaded.get(url);
  if (pending) {
    return pending;
  } else {
    const request = fetchData(url)
      .then(async (response) => {
        if (!response.ok) {
          throw new Error(`${url}: ${response.status} ${response.statusText}`);
        }
        return decodeSubwayTiles(await response.arrayBuffer());
      })
      .catch((error: unknown) => {
        loaded.delete(url);
        throw error;
      });
    loaded.set(url, request);
    return request;
  }
}

function drawLines(
  context: OffscreenCanvasRenderingContext2D,
  subway: Subway,
  coords: TileCoords,
  cellX0: number,
  cellX1: number,
  cellY0: number,
  cellY1: number,
): void {
  const zoom = coords.z;
  const originX = coords.x * TILE_SIZE;
  const originY = coords.y * TILE_SIZE;
  const spacing = laneSpacingPx(zoom, LANE_SPACING_PX, LANE_FULL_ZOOM);
  context.lineWidth = LINE_WIDTH_PX;
  context.lineJoin = "round";
  context.lineCap = "round";
  const drawn = new Set<number>();
  for (let cellX = cellX0; cellX <= cellX1; cellX++) {
    for (let cellY = cellY0; cellY <= cellY1; cellY++) {
      for (const index of subway.buckets.get(`${cellX},${cellY}`) ?? []) {
        if (drawn.has(index)) {
          continue;
        }
        drawn.add(index);
        const { lngs, lats, lanes, normalX, normalY, color } =
          subway.lines[index];
        // Project the whole line: lane offsets and spline controls read vertices outside the tile.
        const pixelX: number[] = [];
        const pixelY: number[] = [];
        for (let vertex = 0; vertex < lngs.length; vertex++) {
          const offset = lanes[vertex] * spacing;
          pixelX.push(
            projectX(lngs[vertex], zoom) - originX + offset * normalX[vertex],
          );
          pixelY.push(
            projectY(lats[vertex], zoom) - originY + offset * normalY[vertex],
          );
        }
        context.strokeStyle = lineColor(color, themeName());
        context.beginPath();
        splinePath(context, pixelX, pixelY);
        context.stroke();
      }
    }
  }
}

function draw(
  context: OffscreenCanvasRenderingContext2D,
  subway: Subway,
  coords: TileCoords,
): void {
  const zoom = coords.z;
  const originX = coords.x * TILE_SIZE;
  const originY = coords.y * TILE_SIZE;
  const northWest = unproject(originX, originY, zoom);
  const southEast = unproject(originX + TILE_SIZE, originY + TILE_SIZE, zoom);
  // Widened by how far a stroke reaches past its line's bounding box: half its width plus a lane shift.
  const spacing = laneSpacingPx(zoom, LANE_SPACING_PX, LANE_FULL_ZOOM);
  const margin = pixelsToDegrees(
    LINE_WIDTH_PX / 2 + subway.widestLane * spacing,
    zoom,
  );
  const cellX0 = Math.floor((northWest.lng - margin) / CELL_DEG);
  const cellX1 = Math.floor((southEast.lng + margin) / CELL_DEG);
  const cellY0 = Math.floor((southEast.lat - margin) / CELL_DEG);
  const cellY1 = Math.floor((northWest.lat + margin) / CELL_DEG);

  drawLines(context, subway, coords, cellX0, cellX1, cellY0, cellY1);
}

export const subwayRenderer: TileRenderer<SubwayParams, Subway> = {
  load: loadSubway,
  draw,
};
