import { expect, test } from "bun:test";
import {
  cumulative,
  DAYS_IN_YEAR,
  normalCurve,
  type Season,
  seasonsThisYear,
  shiftSeason,
  thisYearCurve,
  withoutLeapDay,
} from "./pollen-calendar";

// A smooth year of daily means in °C, coldest in January, warmest in late July.
function year(offset = 0): number[] {
  return Array.from(
    { length: DAYS_IN_YEAR },
    (_, day) =>
      15 + offset - 13 * Math.cos((2 * Math.PI * (day - 15)) / DAYS_IN_YEAR),
  );
}

const NORMAL = normalCurve([year(), year()]);
const TYPICAL: Record<string, Season> = {
  Acer: [67, 92, 122],
  Quercus: [112, 130, 153],
};

test("a year that tracks the normal returns the typical dates", () => {
  const means = year();
  const curve = thisYearCurve(
    means.slice(0, 100),
    means.slice(100, 107),
    NORMAL,
  );
  expect(seasonsThisYear("nyc", TYPICAL, NORMAL, curve)).toEqual(TYPICAL);
});

test("a warmer year moves every date earlier and keeps start < peak < end", () => {
  const warm = year().map((mean) => mean * 1.1);
  const curve = thisYearCurve(warm.slice(0, 100), warm.slice(100, 107), NORMAL);
  const shifted = seasonsThisYear("nyc", TYPICAL, NORMAL, curve);
  for (const [key, [start, peak, end]] of Object.entries(shifted)) {
    const [typicalStart, typicalPeak, typicalEnd] = TYPICAL[key];
    expect(start).toBeLessThan(typicalStart);
    expect(peak).toBeLessThan(typicalPeak);
    expect(end).toBeLessThanOrEqual(typicalEnd);
    expect(start).toBeLessThan(peak);
    expect(peak).toBeLessThan(end);
  }
});

test("the observed days, the forecast and the normal tail join without a gap", () => {
  const means = year(3);
  const curve = thisYearCurve(means.slice(0, 50), means.slice(50, 57), NORMAL);
  expect(curve).toHaveLength(DAYS_IN_YEAR);
  const observed = cumulative(
    means.slice(0, 57).map((mean) => Math.max(0, mean - 5)),
  );
  expect(curve[56]).toBeCloseTo(observed[56]);
  // From day 58 on each day adds exactly the normal's increment.
  expect(curve[57] - curve[56]).toBeCloseTo(NORMAL[57] - NORMAL[56]);
  expect(curve[300] - curve[299]).toBeCloseTo(NORMAL[300] - NORMAL[299]);
});

test("the Bay Area keeps its typical dates whatever the heat", () => {
  const warm = year(5);
  const curve = thisYearCurve(warm.slice(0, 100), [], NORMAL);
  expect(seasonsThisYear("sf", TYPICAL, NORMAL, curve)).toEqual(TYPICAL);
  expect(seasonsThisYear("stl", TYPICAL, NORMAL, curve)).not.toEqual(TYPICAL);
});

test("a date before any heat keeps its day, and a squeezed season stays ordered", () => {
  const cold = Array.from({ length: DAYS_IN_YEAR }, () => 0);
  expect(shiftSeason([10, 20, 30], cold, cold)).toEqual([10, 20, 30]);
  const steep = cumulative(
    Array.from({ length: DAYS_IN_YEAR }, (_, day) => (day === 80 ? 1000 : 0)),
  );
  const [start, peak, end] = shiftSeason([67, 92, 122], NORMAL, steep);
  expect(start).toBeLessThan(peak);
  expect(peak).toBeLessThan(end);
});

test("a leap year drops February 29", () => {
  const leap = Array.from({ length: 366 }, (_, day) => day);
  const dropped = withoutLeapDay(leap);
  expect(dropped).toHaveLength(DAYS_IN_YEAR);
  expect(dropped[58]).toBe(58);
  expect(dropped[59]).toBe(60);
});
