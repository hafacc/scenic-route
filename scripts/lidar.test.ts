import { expect, test } from "bun:test";

// Pins the DEM tile naming against tiles the survey actually stages.
import {
  areaKeep,
  type DemSquare,
  demSquaresOf,
  EAST_BAY_WINDOW,
  EAST_ST_LOUIS_WINDOW,
  OAKLAND_TEST_WINDOW,
  ST_LOUIS_COUNTY_WINDOW,
} from "./lidar";

const named = ({ name }: DemSquare): string => name;

test("the downtown window falls in the one tile it was measured on", () => {
  expect(demSquaresOf(OAKLAND_TEST_WINDOW, "utm10n").map(named)).toEqual([
    "x56y419",
  ]);
});

test("both cities reach the squares the survey staged nothing for", () => {
  const squares = demSquaresOf(EAST_BAY_WINDOW, "utm10n").map(named);
  expect(squares).toContain("x56y419");
  // The survey stages no DEM tile for these three; their ground comes from the point cloud.
  expect(squares).toContain("x55y417");
  expect(squares).toContain("x55y418");
  expect(squares).toContain("x56y417");
});

test("a node is walked only where it touches the area", () => {
  const window = { west: 0, south: 0, east: 0.01, north: 0.01 };
  // The area is the window's western half.
  const keep = areaKeep(window, ({ lng }) => lng < 0.005);
  expect(keep({ west: 0.001, south: 0.001, east: 0.002, north: 0.002 })).toBe(
    true,
  );
  expect(keep({ west: 0.008, south: 0.001, east: 0.009, north: 0.009 })).toBe(
    false,
  );
  expect(keep({ west: -1, south: -1, east: 1, north: 1 })).toBe(true);
});

test("the St. Louis windows fall in the squares the elevation fetch staged", () => {
  expect(demSquaresOf(ST_LOUIS_COUNTY_WINDOW, "utm15n").map(named)).toEqual([
    "x72y427",
    "x72y428",
    "x72y429",
    "x73y427",
    "x73y428",
    "x73y429",
  ]);
  expect(demSquaresOf(EAST_ST_LOUIS_WINDOW, "utm15n").map(named)).toEqual([
    "x74y428",
    "x74y429",
    "x75y428",
    "x75y429",
  ]);
});
