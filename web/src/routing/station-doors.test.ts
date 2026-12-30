// Fixtures are the split station and the underpass in ./transit-graph.fixture.ts.

import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { REPO_ROOT } from "../../scripts/paths";
import { transitFeed } from "./core.fixture";
import type { RouteWeights } from "./cost";
import { buildDirections, formatChangeTime } from "./directions";
import {
  doorStreet,
  ELEVATOR_FLAG,
  isElevatorDoor,
  type RoutingGraph,
} from "./graph";
import { ENTRY_ONLY_FLAG, EXIT_ONLY_FLAG } from "./graph-bytes.fixture";
import type { RouteResult } from "./search";
import type { Snap } from "./snap";
import {
  COMPLEX_NORTH_DOOR_NODE,
  COMPLEX_NORTH_SIDEWALK,
  COMPLEX_SOUTH_DOOR_NODE,
  COMPLEX_SOUTH_SIDEWALK,
  complexGraph,
  departureAt,
  FIRST_DEPARTURE,
  fixtureRoute,
  SPLIT_DOWNTOWN_BOARD,
  SPLIT_EAST_CORNER,
  SPLIT_EAST_DOOR,
  SPLIT_EAST_SIDEWALK,
  SPLIT_ELEVATOR_DOOR,
  SPLIT_NORTH_SIDEWALK,
  SPLIT_NORTH_STATION,
  SPLIT_SOUTH_SIDEWALK,
  SPLIT_SOUTH_STATION,
  SPLIT_STATION,
  SPLIT_UPTOWN_BOARD,
  SPLIT_WEST_CORNER,
  SPLIT_WEST_SIDEWALK,
  snapAtNode,
  splitSchedule,
  splitStationGraph,
  transitWeights,
  UNDERPASS_CROSSING,
  UNDERPASS_EAST_NORTH_SIDEWALK,
  UNDERPASS_NORTH_END,
  UNDERPASS_NORTH_STATION,
  UNDERPASS_SOUTH_DOOR,
  UNDERPASS_SOUTH_STATION,
  UNDERPASS_STATION,
  UNDERPASS_TRANSFER,
  UNDERPASS_WEST_CORNER,
  UNDERPASS_WEST_SIDEWALK,
  underpassGraph,
} from "./transit-graph.fixture";

// The split station with its timetable, leaving at the first train.
function splitRoute(
  graph: RoutingGraph,
  start: Snap,
  dest: Snap,
  routeWeights: RouteWeights,
): Promise<RouteResult | null> {
  return fixtureRoute(
    graph,
    start,
    dest,
    routeWeights,
    departureAt(FIRST_DEPARTURE),
    transitFeed(splitSchedule()),
  );
}

// Part way along, so the exit is a step of its own and its maneuver names the street.
function snapAlong(graph: RoutingGraph, edge: number, fraction: number): Snap {
  const nodeA = graph.edgeNodeA[edge];
  const nodeB = graph.edgeNodeB[edge];
  const point = (node: number): { lat: number; lng: number } => ({
    lat: graph.originLat + graph.nodeQy[node] * graph.scale,
    lng: graph.originLng + graph.nodeQx[node] * graph.scale,
  });
  const from = point(nodeA);
  const to = point(nodeB);
  return {
    edge,
    metersFromA: graph.edgeLength[edge] * fraction,
    point: {
      lat: from.lat + (to.lat - from.lat) * fraction,
      lng: from.lng + (to.lng - from.lng) * fraction,
    },
    distanceMeters: 0,
    component: 0,
  };
}

function doorsUsed(route: RouteResult): number[] {
  return route.steps
    .filter((step) => step.kind === "access")
    .map((step) => step.edge);
}

function stationText(graph: RoutingGraph, route: RouteResult): string[] {
  return buildDirections(graph, route)
    .filter((maneuver) => maneuver.kind === "station")
    .map((maneuver) => maneuver.text);
}

test("the elevator bit reads off an access edge and nothing else", () => {
  const graph = splitStationGraph();
  expect(isElevatorDoor(graph, SPLIT_ELEVATOR_DOOR)).toBe(true);
  expect(isElevatorDoor(graph, SPLIT_EAST_DOOR)).toBe(false);
  // A walking edge uses the top of the flags byte for other things.
  expect(isElevatorDoor(graph, SPLIT_EAST_SIDEWALK)).toBe(false);
});

// Graph written by the tiler and read here; only this ties the two spellings together.
test("the door bits are the ones the tiler writes", () => {
  const source = readFileSync(
    join(REPO_ROOT, "crates/tiler/src/graph.rs"),
    "utf8",
  );
  const bitOf = (name: string): number => {
    const match = source.match(new RegExp(`const ${name}: u8 = 1 << (\\d+);`));
    expect(match, name).not.toBeNull();
    return 1 << Number((match as RegExpMatchArray)[1]);
  };
  expect(bitOf("ACCESS_EXIT_ONLY")).toBe(EXIT_ONLY_FLAG);
  expect(bitOf("ACCESS_ENTRY_ONLY")).toBe(ENTRY_ONLY_FLAG);
  expect(bitOf("ACCESS_ELEVATOR")).toBe(ELEVATOR_FLAG);
});

test("a trip boarding direction 0 crosses to a side-0 door", async () => {
  const graph = splitStationGraph();
  // The nearest way in only reaches downtown, so an uptown rider must pay the crossing.
  const route = (await splitRoute(
    graph,
    snapAtNode(graph, SPLIT_WEST_CORNER, SPLIT_WEST_SIDEWALK),
    snapAlong(graph, SPLIT_NORTH_SIDEWALK, 0.9),
    transitWeights(),
  )) as RouteResult;
  expect(route).not.toBeNull();
  expect(route.steps.some((step) => step.edge === SPLIT_UPTOWN_BOARD)).toBe(
    true,
  );
  expect(doorsUsed(route)[0]).toBe(SPLIT_EAST_DOOR);
  expect(route.steps.some((step) => step.kind === "crossing")).toBe(true);
  expect(stationText(graph, route)[0]).toBe(
    `Enter ${SPLIT_STATION} by the stair on the east side of Flatbush Avenue`,
  );
});

test("a lift is named as one, going in and coming out", async () => {
  const graph = splitStationGraph();
  const route = (await splitRoute(
    graph,
    snapAtNode(graph, SPLIT_WEST_CORNER, SPLIT_WEST_SIDEWALK),
    snapAlong(graph, SPLIT_SOUTH_SIDEWALK, 0.9),
    transitWeights(),
  )) as RouteResult;
  expect(route.steps.some((step) => step.edge === SPLIT_DOWNTOWN_BOARD)).toBe(
    true,
  );
  expect(doorsUsed(route)[0]).toBe(SPLIT_ELEVATOR_DOOR);
  expect(stationText(graph, route)).toEqual([
    `Enter ${SPLIT_STATION} by the elevator on the west side of Flatbush Avenue`,
    `Get off at ${SPLIT_SOUTH_STATION}`,
    `Exit ${SPLIT_SOUTH_STATION} by the stair on the west side of Flatbush Avenue`,
  ]);
  const doors = buildDirections(graph, route)
    .filter((maneuver) => maneuver.kind === "station")
    .map((maneuver) => maneuver.door);
  expect(doors).toEqual(["elevator", undefined, "stair"]);
});

test("a door on a street nothing names leaves the station named alone", async () => {
  const graph = splitStationGraph();
  // A door onto an unnamed path gets no street, and only the station is named.
  for (const edge of graph.transitDoorStreet.keys()) {
    graph.transitDoorStreet.delete(edge);
  }
  const route = (await splitRoute(
    graph,
    snapAtNode(graph, SPLIT_EAST_CORNER, SPLIT_EAST_SIDEWALK),
    snapAtNode(
      graph,
      graph.edgeNodeB[SPLIT_NORTH_SIDEWALK],
      SPLIT_NORTH_SIDEWALK,
    ),
    transitWeights(),
  )) as RouteResult;
  expect(stationText(graph, route).at(-1)).toBe(`Exit ${SPLIT_NORTH_STATION}`);
});

test("a change of train crosses from the station's exit back to its entry", async () => {
  const graph = underpassGraph();
  const route = (await fixtureRoute(
    graph,
    snapAtNode(graph, UNDERPASS_WEST_CORNER, UNDERPASS_WEST_SIDEWALK),
    snapAtNode(graph, UNDERPASS_NORTH_END, UNDERPASS_EAST_NORTH_SIDEWALK),
    transitWeights(),
  )) as RouteResult;

  expect(doorsUsed(route)).toContain(UNDERPASS_TRANSFER);
  expect(route.rides).toHaveLength(2);
  // The step from exit to entry tells a reader nothing the "Change at" does not.
  expect(stationText(graph, route)).toEqual([
    `Enter ${UNDERPASS_SOUTH_STATION} by the stair on the east side of Flatbush Avenue`,
    `Change at ${UNDERPASS_STATION} for the B`,
    `Get off at ${UNDERPASS_NORTH_STATION}`,
    `Exit ${UNDERPASS_NORTH_STATION} by the stair on the east side of Flatbush Avenue`,
  ]);
});

// Naming the door by the approach crossing said "Enter South St", the wrong pavement.
test("a door on a corner is named by its own street and not the one walked in on", async () => {
  const graph = underpassGraph();
  expect(doorStreet(graph, UNDERPASS_SOUTH_DOOR)).toEqual({
    street: "FLATBUSH AVE",
    side: "east",
  });
  const route = (await fixtureRoute(
    graph,
    snapAtNode(graph, UNDERPASS_WEST_CORNER, UNDERPASS_WEST_SIDEWALK),
    snapAtNode(graph, UNDERPASS_NORTH_END, UNDERPASS_EAST_NORTH_SIDEWALK),
    transitWeights(),
  )) as RouteResult;
  const steps = route.steps;
  const door = steps.findIndex((step) => step.edge === UNDERPASS_SOUTH_DOOR);
  expect(steps[door - 1].edge).toBe(UNDERPASS_CROSSING);
  expect(stationText(graph, route)[0]).toBe(
    `Enter ${UNDERPASS_SOUTH_STATION} by the stair on the east side of Flatbush Avenue`,
  );
});

test("a change is timed to the half minute", () => {
  expect(formatChangeTime(90)).toBe("~1½ min");
  expect(formatChangeTime(112)).toBe("~2 min");
  expect(formatChangeTime(20)).toBe("~½ min");
  expect(formatChangeTime(300)).toBe("~5 min");
});

// The walk between two stations of a complex is the change's own, not an alight's 0 m.
test("a change between two stations of a complex names both, the line, and the walk", async () => {
  const graph = complexGraph();
  const route = (await fixtureRoute(
    graph,
    snapAtNode(graph, COMPLEX_SOUTH_DOOR_NODE, COMPLEX_SOUTH_SIDEWALK),
    snapAtNode(graph, COMPLEX_NORTH_DOOR_NODE, COMPLEX_NORTH_SIDEWALK),
    transitWeights(),
  )) as RouteResult;

  const maneuvers = buildDirections(graph, route).filter(
    (maneuver) => maneuver.kind === "station" || maneuver.kind === "transit",
  );
  expect(maneuvers.map((maneuver) => maneuver.text)).toEqual([
    "Enter Chambers St by the stair on the east side of 8th Avenue",
    "Take the A at 8:04 AM toward 14 St (1 stop)",
    "Change at 14 St for the L at 8 Av (500 ft, ~1½ min)",
    "Take the L at 8:10 AM toward Bedford Av (1 stop)",
    "Get off at Bedford Av",
    "Exit Bedford Av by the stair on the east side of 8th Avenue",
  ]);
  const change = maneuvers[2];
  expect(change.station).toBe("change");
  expect(change.lengthMeters).toBeCloseTo(145, 0);
});
