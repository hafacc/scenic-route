// Your walks as lines for the glow ./heat-raster.ts draws; cut here, where the graph is.

import type { FamiliarField } from "../routing/familiar";
import { edgePath, type RoutingGraph } from "../routing/graph";
import { projectX, projectY } from "../tiles/mercator";
import { joinWalks } from "./joins";

/** Values per line: its two ends in zoom-0 world pixels, then its familiarity. */
export const HEAT_LINE_VALUES = 5;

/** Every straight piece of the streets walked, joined over intersections. */
export function heatLines(
  graph: RoutingGraph,
  field: FamiliarField,
): Float64Array<ArrayBuffer> {
  const strengths = joinWalks(graph, field.edges);
  const lines: number[] = [];
  for (let edge = 0; edge < graph.edgeCount; edge++) {
    if (strengths[edge] === 0) {
      continue;
    }
    const familiarity = strengths[edge] / 255;
    const { lngs, lats } = edgePath(graph, edge);
    for (let vertex = 0; vertex + 1 < lngs.length; vertex++) {
      lines.push(
        projectX(lngs[vertex], 0),
        projectY(lats[vertex], 0),
        projectX(lngs[vertex + 1], 0),
        projectY(lats[vertex + 1], 0),
        familiarity,
      );
    }
  }
  return Float64Array.from(lines);
}
