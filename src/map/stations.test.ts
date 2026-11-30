import { expect, test } from "bun:test";
import { decodeSubway } from "../subway/format";
import { encodeSbwy, type Station } from "../subway/sbwy.fixture";
import {
  bulletImageId,
  drawBullets,
  type Stations,
  stationFeatures,
  stationMarkers,
} from "./stations";

const LAT = 40.75;
const LNG = -73.98;
const METERS_PER_DEGREE = 111_320;

// A point `meters` east of the fixture's station spot.
function east(meters: number): { lng: number; lat: number } {
  return {
    lng: LNG + meters / (METERS_PER_DEGREE * Math.cos((LAT * Math.PI) / 180)),
    lat: LAT,
  };
}

const SIX = { color: "009952", shortName: "6", lines: [] };
const SEVEN = { color: "9a38a1", shortName: "7", lines: [] };

function markersOf(
  routes: readonly { color: string; shortName: string }[],
  stations: readonly Station[],
): Stations {
  return stationMarkers(
    decodeSubway(
      encodeSbwy(
        routes.map((route) => ({ ...route, lines: [] })),
        stations,
      ),
    ),
  );
}

type Op = { op: string; fill: string };

function recordingContext(
  ops: Op[],
  legends: string[],
): OffscreenCanvasRenderingContext2D {
  const record = (op: string) => () => {
    ops.push({ op, fill: String(context.fillStyle) });
  };
  const context = {
    lineWidth: 0,
    strokeStyle: "",
    fillStyle: "",
    font: "",
    textAlign: "",
    textBaseline: "",
    beginPath: () => {},
    moveTo: record("moveTo"),
    lineTo: record("lineTo"),
    closePath: () => {},
    arc: record("arc"),
    fill: () => {},
    stroke: () => {},
    save: () => {},
    restore: () => {},
    translate: () => {},
    scale: () => {},
    measureText: (text: string) => ({ width: text.length * 6 }),
    fillText: (text: string) => {
      legends.push(text);
    },
  } as unknown as OffscreenCanvasRenderingContext2D;
  return context;
}

function drawn(
  stations: Stations,
  marker: number,
): { ops: Op[]; legends: string[] } {
  const ops: Op[] = [];
  const legends: string[] = [];
  drawBullets(
    recordingContext(ops, legends),
    stations.bullets,
    stations.markers[marker].routes,
    0,
    0,
    "light",
  );
  return { ops, legends };
}

// A marker's bullets say which routes call, in their own colors, with the name riders read.
test("a station's bullets are its routes, in their colors and names", () => {
  const stations = markersOf(
    [SIX, SEVEN],
    [{ ...east(0), name: "Grand Central", routes: 0b11 }],
  );
  const { ops, legends } = drawn(stations, 0);
  expect(ops.filter(({ op }) => op === "arc").map(({ fill }) => fill)).toEqual([
    "#009952",
    "#9a38a1",
  ]);
  expect(legends).toEqual(["6", "7"]);
});

// A route named for another plus an X is its express, which the MTA signs as a diamond.
test("an express variant draws as a diamond around the local's name", () => {
  const stations = markersOf(
    [SIX, { ...SIX, shortName: "6X" }],
    [{ ...east(0), name: "Hunts Point Av", routes: 0b11 }],
  );
  // One bullet: an express stop is always a local stop too, so the diamond says both.
  expect(stations.markers[0].routes).toEqual([1]);
  const { ops, legends } = drawn(stations, 0);
  expect(legends).toEqual(["6"]);
  expect(ops.filter(({ op }) => op === "arc").length).toBe(0);
  expect(ops.filter(({ op }) => op === "lineTo").length).toBe(3);
});

// Muni's per-direction and NYC's per-complex records merge into one marker with the union of routes.
test("records naming one place merge into a single marker", () => {
  // 90 m is past SAME_PLACE_METERS, so only the shared name joins the first two.
  const [west, middle, farther] = [east(0), east(90), east(180)];
  const { markers } = markersOf(
    [SIX, SEVEN],
    [
      { ...west, name: "Court Sq", routes: 0b01 },
      { ...middle, name: "Court Sq", routes: 0b10 },
      { ...farther, name: "21 St", routes: 0b01 },
    ],
  );
  expect(markers.map(({ name }) => name)).toEqual(["Court Sq", "21 St"]);
  // The survivor carries both routes and sits between the records it swallowed.
  expect(markers[0].routes).toEqual([0, 1]);
  expect(markers[0].lng).toBeCloseTo((west.lng + middle.lng) / 2, 6);
});

// A shared complex is a passage, not one station, so transfer data only vetoes a merge.
test("a passage between two stations does not make them one marker", () => {
  const { markers } = markersOf(
    [SIX, SEVEN],
    [
      { ...east(0), name: "Cortlandt St", routes: 0b01, complex: 7 },
      { ...east(180), name: "Chambers St", routes: 0b10, complex: 7 },
    ],
  );
  expect(markers.map(({ name }) => name)).toEqual([
    "Cortlandt St",
    "Chambers St",
  ]);
});

// Rector St: the 1 and N/R/W stand 49.5 m apart under one name; only the transfers keep them apart.
test("records in different complexes stay apart however close", () => {
  const { markers } = markersOf(
    [SIX, SEVEN],
    [
      { ...east(0), name: "Rector St", routes: 0b01, complex: 7 },
      { ...east(30), name: "Rector St", routes: 0b10, complex: 8 },
    ],
  );
  expect(markers.map(({ name }) => name)).toEqual(["Rector St", "Rector St"]);
  expect(markers.map(({ routes }) => routes)).toEqual([[0], [1]]);
});

test("a station's disc is ringed in its routes' one color, else neutral", () => {
  const { markers } = markersOf(
    [SIX, { ...SIX, shortName: "5" }, SEVEN],
    [
      { ...east(0), name: "86 St", routes: 0b011 },
      { ...east(1000), name: "Grand Central", routes: 0b111 },
    ],
  );
  expect(markers.map(({ ring }) => ring)).toEqual(["#009952", "#334155"]);
});

test("names are offered a place busiest station first, and blocks share images", () => {
  const stations = markersOf(
    [SIX, SEVEN],
    [
      { ...east(0), name: "51 St", routes: 0b01 },
      { ...east(1000), name: "Grand Central", routes: 0b11 },
      { ...east(2000), name: "33 St", routes: 0b01 },
      { ...east(3000), name: "Nowhere", routes: 0 },
    ],
  );
  const { features } = stationFeatures("nyc", stations);
  const properties = features.map((feature) => feature.properties);
  expect(properties.map(({ rank }) => rank)).toEqual([1, 0, 2, 3]);
  expect(properties.map(({ bullets }) => bullets)).toEqual([
    bulletImageId("nyc", [0]),
    bulletImageId("nyc", [0, 1]),
    bulletImageId("nyc", [0]),
    "",
  ]);
  // A wider block pushes its name further right; bigger bullets push every name further out.
  const [single, pair] = properties;
  expect(pair["offset-large"][0]).toBeGreaterThan(single["offset-large"][0]);
  expect(single["offset-large"][0]).toBeGreaterThan(single["offset-small"][0]);
  expect(single["offset-large"][1]).toBeGreaterThan(single["offset-small"][1]);
});
