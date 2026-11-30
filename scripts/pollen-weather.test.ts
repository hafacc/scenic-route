import { expect, test } from "bun:test";
import { forecastDays, nonLeapMeans } from "./pollen-weather";

// A leap-year week straddling February 29, highs and lows in °C as the grid sends them.
const GRID = {
  properties: {
    maxTemperature: {
      values: [
        { validTime: "2028-02-28T14:00:00+00:00/PT12H", value: 10 },
        { validTime: "2028-02-29T14:00:00+00:00/PT12H", value: 20 },
        { validTime: "2028-03-01T14:00:00+00:00/PT12H", value: 30 },
      ],
    },
    minTemperature: {
      values: [
        { validTime: "2028-02-28T00:00:00+00:00/PT14H", value: 0 },
        { validTime: "2028-02-29T00:00:00+00:00/PT14H", value: 10 },
        { validTime: "2028-03-01T00:00:00+00:00/PT14H", value: 20 },
      ],
    },
  },
};

test("forecast days carry their dates, and February 29 drops out like an observed day", () => {
  const days = forecastDays(GRID, "2028-02-28", 7);
  expect(days.map(({ date }) => date)).toEqual([
    "2028-02-28",
    "2028-02-29",
    "2028-03-01",
  ]);
  expect(nonLeapMeans(days)).toEqual([5, 25]);
});
