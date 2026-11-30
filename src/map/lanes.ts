import type { Feature, LineString } from "geojson";
import type { ExpressionSpecification } from "maplibre-gl";
import { projectX, projectY, unproject } from "../tiles/mercator";
import { metersPerLng } from "../tiles/polylines";
import { glZoom } from "./zoom";

// Lanes as MapLibre lines: a line cut where its lane changes, each piece offset by lane x gap(zoom).

/** The gap between lanes: `spacingPx` from tile zoom `fullZoom` up, shrinking with the ground below. */
export interface LaneSpacing {
  spacingPx: number;
  fullZoom: number;
}

/** The property a lane feature carries: its signed offset in lanes, positive to the line's right. */
export const LANE_PROPERTY = "lane";

// The lowest zoom MapLibre draws at; below the full zoom the curve is the same from any stop.
const LOW_GL_ZOOM = 0;
// Lanes this close are one lane: blends are long, so a real step is never this small.
const SAME_LANE = 1e-9;
// How many original segments ahead a densified point may be matched to its lane.
const MATCH_WINDOW = 8;

/**
 * `line-offset` for lane features: lane x `laneSpacingPx(zoom)`, continuous at every zoom.
 *
 * Base-2 interpolation between a low stop and the full-zoom stop is `spacing x 2^(zoom - fullZoom)`
 * exactly, and the last stop holds above it.
 */
export function laneOffset({
  spacingPx,
  fullZoom,
}: LaneSpacing): ExpressionSpecification {
  const fullGlZoom = glZoom(fullZoom);
  return [
    "interpolate",
    ["exponential", 2],
    ["zoom"],
    LOW_GL_ZOOM,
    ["*", ["get", LANE_PROPERTY], spacingPx * 2 ** (LOW_GL_ZOOM - fullGlZoom)],
    fullGlZoom,
    ["*", ["get", LANE_PROPERTY], spacingPx],
  ];
}

/** Draws a smoothed path through projected points, as `splinePath` and `roundedPath` do. */
type PathShape = (
  sink: {
    moveTo(x: number, y: number): void;
    lineTo(x: number, y: number): void;
    bezierCurveTo(
      controlX1: number,
      controlY1: number,
      controlX2: number,
      controlY2: number,
      x: number,
      y: number,
    ): void;
  },
  xs: readonly number[],
  ys: readonly number[],
) => void;

/** A line with a lane number at every vertex. */
interface LanePath {
  lngs: Float64Array;
  lats: Float64Array;
  lanes: Float64Array;
}

/** How a line is densified: its shape drawn at `zoom`, then cut so no piece exceeds `stepMeters`. */
interface Densify {
  shape: PathShape;
  zoom: number; // tile zoom the shape's pixel constants are meant at
  // laneRibbons' lanes are constant within a cell of this size, so averaging over it turns their steps into ramps.
  cellMeters: number;
  stepMeters: number;
  latitude: number; // where `stepMeters` is measured
}

/** Collects a path's moves as points no further apart than `step`. */
class PointSink {
  readonly xs: number[] = [];
  readonly ys: number[] = [];

  constructor(private readonly step: number) {}

  moveTo(x: number, y: number): void {
    this.xs.push(x);
    this.ys.push(y);
  }

  lineTo(x: number, y: number): void {
    const fromX = this.xs[this.xs.length - 1];
    const fromY = this.ys[this.ys.length - 1];
    const pieces = Math.max(
      1,
      Math.ceil(Math.hypot(x - fromX, y - fromY) / this.step),
    );
    for (let piece = 1; piece <= pieces; piece++) {
      this.xs.push(fromX + ((x - fromX) * piece) / pieces);
      this.ys.push(fromY + ((y - fromY) * piece) / pieces);
    }
  }

  bezierCurveTo(
    controlX1: number,
    controlY1: number,
    controlX2: number,
    controlY2: number,
    x: number,
    y: number,
  ): void {
    const fromX = this.xs[this.xs.length - 1];
    const fromY = this.ys[this.ys.length - 1];
    // The control polygon is never shorter than the curve.
    const reach =
      Math.hypot(controlX1 - fromX, controlY1 - fromY) +
      Math.hypot(controlX2 - controlX1, controlY2 - controlY1) +
      Math.hypot(x - controlX2, y - controlY2);
    const pieces = Math.max(1, Math.ceil(reach / this.step));
    for (let piece = 1; piece <= pieces; piece++) {
      const along = piece / pieces;
      const rest = 1 - along;
      const fromWeight = rest * rest * rest;
      const firstWeight = 3 * rest * rest * along;
      const secondWeight = 3 * rest * along * along;
      const toWeight = along * along * along;
      this.xs.push(
        fromWeight * fromX +
          firstWeight * controlX1 +
          secondWeight * controlX2 +
          toWeight * x,
      );
      this.ys.push(
        fromWeight * fromY +
          firstWeight * controlY1 +
          secondWeight * controlY2 +
          toWeight * y,
      );
    }
  }
}

/**
 * The line drawn through `shape` in ground units, as points at most `stepMeters` apart.
 *
 * Each point is matched to the nearest place on the original line, read forward only so a line
 * doubling back is matched to the leg it is on, and takes the lane there averaged over one cell
 * of line: laneRibbons reads a lane per cell, so a blend arrives as a staircase, and the average
 * turns each tread and riser into one even slope.
 */
export function densifyLanes(
  lngs: Float64Array,
  lats: Float64Array,
  lanes: Float64Array,
  { shape, zoom, cellMeters, stepMeters, latitude }: Densify,
): LanePath {
  const metersPerPx = (metersPerLng(latitude) * 360) / (256 * 2 ** zoom);
  const xs = Array.from(lngs, (lng) => projectX(lng, zoom));
  const ys = Array.from(lats, (lat) => projectY(lat, zoom));
  const line = new PointSink(stepMeters / metersPerPx);
  shape(line, xs, ys);

  // Distance along the line at each vertex, and the lane's running integral over it.
  const along = new Float64Array(xs.length);
  const integral = new Float64Array(xs.length);
  for (let vertex = 1; vertex < xs.length; vertex++) {
    const length = Math.hypot(
      xs[vertex] - xs[vertex - 1],
      ys[vertex] - ys[vertex - 1],
    );
    along[vertex] = along[vertex - 1] + length;
    integral[vertex] =
      integral[vertex - 1] + (length * (lanes[vertex - 1] + lanes[vertex])) / 2;
  }
  const total = along[along.length - 1] ?? 0;
  const integralTo = (distance: number): number => {
    let vertex = 0;
    let high = along.length - 1;
    while (vertex < high) {
      const middle = (vertex + high + 1) >> 1;
      if (along[middle] <= distance) {
        vertex = middle;
      } else {
        high = middle - 1;
      }
    }
    if (vertex >= along.length - 1) {
      return integral[along.length - 1];
    } else {
      const length = along[vertex + 1] - along[vertex];
      const into = distance - along[vertex];
      const share = length > 0 ? into / length : 0;
      const laneThere =
        lanes[vertex] + (lanes[vertex + 1] - lanes[vertex]) * share;
      return integral[vertex] + (into * (lanes[vertex] + laneThere)) / 2;
    }
  };
  const halfWindow = cellMeters / metersPerPx / 2;
  const averageLane = (distance: number): number => {
    const from = Math.max(0, distance - halfWindow);
    const to = Math.min(total, distance + halfWindow);
    if (to > from) {
      return (integralTo(to) - integralTo(from)) / (to - from);
    } else {
      return lanes[0] ?? 0;
    }
  };

  const count = line.xs.length;
  const outLngs = new Float64Array(count);
  const outLats = new Float64Array(count);
  const outLanes = new Float64Array(count);
  let segment = 0;
  for (let point = 0; point < count; point++) {
    const pointX = line.xs[point];
    const pointY = line.ys[point];
    let best = Number.POSITIVE_INFINITY;
    let bestSegment = segment;
    let bestShare = 0;
    const last = Math.min(segment + MATCH_WINDOW, xs.length - 2);
    for (let candidate = segment; candidate <= last; candidate++) {
      const runX = xs[candidate + 1] - xs[candidate];
      const runY = ys[candidate + 1] - ys[candidate];
      const length = runX * runX + runY * runY;
      const share =
        length > 0
          ? Math.min(
              1,
              Math.max(
                0,
                ((pointX - xs[candidate]) * runX +
                  (pointY - ys[candidate]) * runY) /
                  length,
              ),
            )
          : 0;
      const away = Math.hypot(
        xs[candidate] + runX * share - pointX,
        ys[candidate] + runY * share - pointY,
      );
      if (away < best) {
        best = away;
        bestSegment = candidate;
        bestShare = share;
      }
    }
    segment = bestSegment;
    const distance =
      along.length > 1
        ? along[segment] + (along[segment + 1] - along[segment]) * bestShare
        : 0;
    const { lng, lat } = unproject(pointX, pointY, zoom);
    outLngs[point] = lng;
    outLats[point] = lat;
    outLanes[point] = averageLane(distance);
  }
  return { lngs: outLngs, lats: outLats, lanes: outLanes };
}

/**
 * Which way a ribbon's normals point: +1 to the line's left on the map, as laneRibbons' sense, -1 right.
 *
 * Read off the normals, which carry the sense, at the vertex where they cross the line most squarely.
 */
export function ribbonSense(
  lngs: Float64Array,
  lats: Float64Array,
  normalX: Float64Array,
  normalY: Float64Array,
): number {
  let strongest = 0;
  for (let vertex = 0; vertex + 1 < lngs.length; vertex++) {
    const runX = projectX(lngs[vertex + 1], 0) - projectX(lngs[vertex], 0);
    const runY = projectY(lats[vertex + 1], 0) - projectY(lats[vertex], 0);
    const length = Math.hypot(runX, runY);
    if (length > 0) {
      const cross = (normalX[vertex] * runY - normalY[vertex] * runX) / length;
      if (Math.abs(cross) > Math.abs(strongest)) {
        strongest = cross;
      }
    }
  }
  return strongest < 0 ? -1 : 1;
}

/**
 * A lane path as line features: each stretch of one lane whole, each step of a blend on its own.
 *
 * A blend step carries the mean of its two ends. `sense` is the ribbon's (see `ribbonSense`): the
 * normals point left for +1, and MapLibre offsets to the right, so the offset is `-sense x lane`.
 */
export function laneFeatures<Properties extends object>(
  { lngs, lats, lanes }: LanePath,
  sense: number,
  properties: Properties,
): Feature<LineString, Properties & { [LANE_PROPERTY]: number }>[] {
  const features: Feature<
    LineString,
    Properties & { [LANE_PROPERTY]: number }
  >[] = [];
  const piece = (from: number, to: number, lane: number): void => {
    const coordinates: [number, number][] = [];
    for (let vertex = from; vertex <= to; vertex++) {
      coordinates.push([lngs[vertex], lats[vertex]]);
    }
    features.push({
      type: "Feature",
      geometry: { type: "LineString", coordinates },
      // `0 - x` rather than `-x`, so a lane of 0 is not -0.
      properties: { ...properties, [LANE_PROPERTY]: 0 - sense * lane },
    });
  };
  let runStart = 0;
  for (let vertex = 0; vertex + 1 < lngs.length; vertex++) {
    if (Math.abs(lanes[vertex + 1] - lanes[vertex]) > SAME_LANE) {
      if (vertex > runStart) {
        piece(runStart, vertex, lanes[runStart]);
      }
      piece(vertex, vertex + 1, (lanes[vertex] + lanes[vertex + 1]) / 2);
      runStart = vertex + 1;
    }
  }
  if (lngs.length - 1 > runStart) {
    piece(runStart, lngs.length - 1, lanes[runStart]);
  }
  return features;
}
