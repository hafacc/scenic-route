import { expect, test } from "bun:test";
import { encodeSbwy } from "../subway/sbwy.fixture";
import { projectX, projectY, unproject } from "./mercator";
import type { SubwayParams } from "./protocol";
import { decodeSubwayTiles, subwayRenderer } from "./subway";

// Pins per-stretch lanes (on its track alone, offset in a trunk) and agreement across tile seams.

const TILE_SIZE = 256;
const TILE_X = 9650;
const TILE_Y = 12317;

type PathOp = { op: string; args: number[]; stroke: string; fill: string };

function recordingContext(ops: PathOp[]): OffscreenCanvasRenderingContext2D {
  let pending: PathOp[] = [];
  const record = (op: string) => {
    return (...args: number[]) => {
      pending.push({
        op,
        args,
        stroke: String(context.strokeStyle),
        fill: String(context.fillStyle),
      });
    };
  };
  const context = {
    lineWidth: 0,
    lineJoin: "",
    lineCap: "",
    strokeStyle: "",
    fillStyle: "",
    beginPath: () => {
      pending = [];
    },
    moveTo: record("moveTo"),
    lineTo: record("lineTo"),
    closePath: () => {},
    bezierCurveTo: record("bezierCurveTo"),
    arc: record("arc"),
    fill: () => {},
    stroke: () => {
      ops.push(...pending);
    },
  } as unknown as OffscreenCanvasRenderingContext2D;
  return context;
}

// Every 40 px, so consecutive vertices land in different trunk cells, as real 46.6 m spacing does.
function eastward(
  zoom: number,
  fromStep: number,
  toStep: number,
): { lng: number; lat: number }[] {
  const startX = TILE_X * TILE_SIZE;
  const startY = TILE_Y * TILE_SIZE;
  const points = [];
  for (let step = fromStep; step <= toStep; step++) {
    points.push(unproject(startX + step * 40, startY, zoom));
  }
  return points;
}

const params: SubwayParams = { kind: "subway", url: "test" };

function drawTile(
  data: ReturnType<typeof decodeSubwayTiles>,
  tileX: number,
  tileY: number,
  zoom: number,
): PathOp[] {
  const ops: PathOp[] = [];
  subwayRenderer.draw(
    recordingContext(ops),
    data,
    { x: tileX, y: tileY, z: zoom },
    params,
    1,
  );
  // Back into world pixels, which is where two tiles' drawings are comparable.
  return ops.map(({ op, args, stroke, fill }) => ({
    op,
    stroke,
    fill,
    args: args.map((value, index) =>
      index % 2 === 0 ? value + tileX * TILE_SIZE : value + tileY * TILE_SIZE,
    ),
  }));
}

test("neighboring tiles draw a line at the same world position", () => {
  const zoom = 16;
  const data = decodeSubwayTiles(
    encodeSbwy(
      [{ color: "009952", shortName: "6", lines: [eastward(zoom, 0, 14)] }],
      [],
    ),
  );
  const left = drawTile(data, TILE_X, TILE_Y, zoom);
  const right = drawTile(data, TILE_X + 1, TILE_Y, zoom);
  expect(left.length).toBeGreaterThan(1);
  for (const [index, op] of left.entries()) {
    expect(op.op).toBe(right[index].op);
    expect(op.stroke).toBe(right[index].stroke);
    for (const [axis, value] of op.args.entries()) {
      expect(value).toBeCloseTo(right[index].args[axis], 6);
    }
  }
});

test("routes take the color the feed publishes for them", () => {
  const zoom = 16;
  const data = decodeSubwayTiles(
    encodeSbwy(
      [
        { color: "009952", shortName: "6", lines: [eastward(zoom, 0, 14)] },
        { color: "d82233", shortName: "1", lines: [eastward(zoom, 0, 14)] },
      ],
      [],
    ),
  );
  const strokes = new Set(
    drawTile(data, TILE_X, TILE_Y, zoom).map(({ stroke }) => stroke),
  );
  expect(strokes).toEqual(new Set(["#009952", "#d82233"]));
});

// A route sharing a trunk moves off the track, and goes back onto it past the junction.
test("a route takes a lane in a trunk and its own track alone", () => {
  const zoom = 16;
  const shared = 6; // the trunk both routes run, in eastward()'s steps
  const data = decodeSubwayTiles(
    encodeSbwy(
      [
        {
          color: "009952",
          shortName: "4",
          lines: [eastward(zoom, 0, shared + 14)],
        },
        { color: "d82233", shortName: "1", lines: [eastward(zoom, 0, shared)] },
      ],
      [],
    ),
  );
  const drawn = drawTile(data, TILE_X, TILE_Y, zoom);
  const trunkY = TILE_Y * TILE_SIZE;
  const lane = (stroke: string, atX: number) => {
    const nearest = drawn
      .filter((op) => op.stroke === stroke && op.op === "bezierCurveTo")
      .map(({ args }) => ({ x: args[4], y: args[5] }))
      .reduce((best, point) =>
        Math.abs(point.x - atX) < Math.abs(best.x - atX) ? point : best,
      );
    return nearest.y - trunkY;
  };
  const startX = TILE_X * TILE_SIZE;
  // Inside the trunk the two are a lane apart, and neither is on the track the other holds.
  expect(
    Math.abs(lane("#009952", startX) - lane("#d82233", startX)),
  ).toBeGreaterThan(2);
  // Well past where the 1 stops, the 4 is back on its own track.
  expect(Math.abs(lane("#009952", startX + (shared + 12) * 40))).toBeLessThan(
    0.5,
  );
});

// A cell edge `gap` px west of a tile edge at `zoom`, so a line just past it is filed out of the tile's cells.
function cellEdgeNearTile(
  zoom: number,
  low: number,
  high: number,
): { lng: number; tileX: number } {
  for (let cell = -7400; ; cell++) {
    const lng = cell * 0.01;
    const x = projectX(lng, zoom);
    const gap = TILE_SIZE - (x % TILE_SIZE);
    if (gap >= low && gap <= high) {
      return { lng, tileX: Math.floor(x / TILE_SIZE) + 1 };
    }
  }
}

test("a line filed just outside the tile's cells still strokes its half-width in", () => {
  const zoom = 18;
  // Under half the 2 px stroke west of the tile once 2e-6° (~0.4 px) past the cell edge.
  const { lng, tileX } = cellEdgeNearTile(zoom, 0.1, 0.4);
  const line = [
    { lng: lng - 2e-6, lat: 40.7 },
    { lng: lng - 2e-6, lat: 40.71 },
  ];
  const data = decodeSubwayTiles(
    encodeSbwy([{ color: "009952", shortName: "6", lines: [line] }], []),
  );
  const tileY = Math.floor(projectY(40.705, zoom) / TILE_SIZE);
  expect(drawTile(data, tileX, tileY, zoom).length).toBeGreaterThan(0);
});
