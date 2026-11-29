import { afterEach, expect, test } from "bun:test";
import {
  expandValidTime,
  fetchWind,
  getForecast,
  nearestPoint,
  parseGrid,
  ROUTE_WIND_HOURS,
  requestWind,
  routeWinds,
  subscribeWind,
  tailWeight,
  WIND_POINTS,
  windAt,
  windLine,
} from "./wind";

const HOUR = 3600 * 1000;
const START = Date.parse("2027-05-05T12:00:00+00:00");

const GRID = {
  properties: {
    windDirection: {
      uom: "wmoUnit:degree_(angle)",
      values: [
        { validTime: "2027-05-05T12:00:00+00:00/PT2H", value: 270 },
        { validTime: "2027-05-05T14:00:00+00:00/PT1H", value: 0 },
      ],
    },
    windSpeed: {
      uom: "wmoUnit:km_h-1",
      values: [{ validTime: "2027-05-05T12:00:00+00:00/PT3H", value: 18 }],
    },
  },
};

test("a validTime's duration expands into whole hours", () => {
  expect(expandValidTime("2027-05-05T12:00:00+00:00/PT3H")).toEqual({
    startMs: START,
    hours: 3,
  });
  expect(expandValidTime("2027-05-05T12:00:00+00:00/P1DT6H")?.hours).toBe(30);
  expect(expandValidTime("2027-05-05T12:00:00+00:00/P2D")?.hours).toBe(48);
  expect(expandValidTime("nonsense")).toBeNull();
});

test("the grid parses to hourly bearings and m/s", () => {
  const forecast = parseGrid(GRID);
  expect(forecast?.startMs).toBe(START);
  expect(forecast?.fromDeg).toEqual([270, 270, 0]);
  expect(forecast?.speed).toEqual([5, 5, 5]);
  expect(windAt(forecast, START + 90 * 60 * 1000, START)).toEqual({
    fromDeg: 270,
    speed: 5,
  });
  expect(windAt(forecast, START + 3 * HOUR, START)).toBeNull();
  expect(parseGrid({ properties: {} })).toBeNull();
});

test("a date more than a week out has no wind, even inside the forecast's span", () => {
  const long = {
    startMs: START,
    fromDeg: Array.from({ length: 24 * 9 }, () => 90),
    speed: Array.from({ length: 24 * 9 }, () => 4),
  };
  expect(windAt(long, START + 6 * 24 * HOUR, START)).not.toBeNull();
  expect(windAt(long, START + 8 * 24 * HOUR, START)).toBeNull();
  expect(windLine(null)).toBe("No wind forecast for this time");
});

test("each city takes its own point, and the Bay its nearer side", () => {
  expect(nearestPoint(40.75, -73.98).id).toBe("nyc");
  expect(nearestPoint(38.63, -90.25).id).toBe("stl");
  expect(nearestPoint(37.76, -122.43).id).toBe("sf-west");
  expect(nearestPoint(37.81, -122.27).id).toBe("sf-east");
});

test("the tail is off in calm air and full from 5 m/s", () => {
  expect(tailWeight(0)).toBe(0);
  expect(tailWeight(1)).toBe(0);
  expect(tailWeight(3)).toBeCloseTo(0.5);
  expect(tailWeight(5)).toBe(1);
  expect(tailWeight(9)).toBe(1);
  expect(windLine({ fromDeg: 268, speed: 5 })).toBe(
    "Wind from the west, 11 mph",
  );
  expect(windLine({ fromDeg: 0, speed: 0.5 })).toBe(
    "Calm air: pollen stays near its trees",
  );
});

const stored = new Map<string, string>();
const original = globalThis.localStorage;
afterEach(() => {
  stored.clear();
  Object.defineProperty(globalThis, "localStorage", {
    value: original,
    configurable: true,
  });
});

test("a stored grid URL that answers 404 is looked up again", async () => {
  Object.defineProperty(globalThis, "localStorage", {
    value: {
      getItem: (key: string) => stored.get(key) ?? null,
      setItem: (key: string, value: string) => stored.set(key, value),
      removeItem: (key: string) => stored.delete(key),
    },
    configurable: true,
  });
  const point = WIND_POINTS[0];
  stored.set(`scenic-route:nws-grid:${point.id}`, "https://old.invalid/grid");
  const asked: string[] = [];
  const load = (async (input: string | URL | Request) => {
    const url = String(input);
    asked.push(url);
    if (url === "https://old.invalid/grid") {
      return new Response(null, { status: 404 });
    } else if (url.includes("/points/")) {
      return Response.json({
        properties: { forecastGridData: "https://new.invalid/grid" },
      });
    } else {
      return Response.json(GRID);
    }
  }) as typeof fetch;
  const forecast = await fetchWind(point, load);
  expect(forecast?.speed[0]).toBe(5);
  expect(asked).toEqual([
    "https://old.invalid/grid",
    "https://api.weather.gov/points/40.7306,-73.9866",
    "https://new.invalid/grid",
  ]);
  expect(stored.get(`scenic-route:nws-grid:${point.id}`)).toBe(
    "https://new.invalid/grid",
  );
});

test("a failed forecast read is asked again within the hour", async () => {
  const realFetch = globalThis.fetch;
  const realWarn = console.warn;
  const point = WIND_POINTS[2];
  let gridReads = 0;
  globalThis.fetch = (async (input: string | URL | Request) => {
    if (String(input).includes("/points/")) {
      return Response.json({
        properties: { forecastGridData: "https://grid.invalid/grid" },
      });
    } else {
      gridReads += 1;
      return gridReads === 1
        ? new Response(null, { status: 503 })
        : Response.json(GRID);
    }
  }) as typeof fetch;
  console.warn = () => {};
  const landed = (): Promise<void> =>
    new Promise((resolve) => {
      const stop = subscribeWind(() => {
        stop();
        resolve();
      });
    });
  try {
    let next = landed();
    requestWind(point, START);
    await next;
    expect(getForecast(point)).toBeNull();
    next = landed();
    requestWind(point, START + 60_000);
    await next;
    expect(getForecast(point)?.speed[0]).toBe(5);
  } finally {
    globalThis.fetch = realFetch;
    console.warn = realWarn;
  }
  expect(gridReads).toBe(2);
});

test("a route asks for three hours of wind, each unknown until a forecast is held", () => {
  expect(ROUTE_WIND_HOURS).toBe(3);
  expect(routeWinds(WIND_POINTS[1], START, START)).toEqual([null, null, null]);
});
