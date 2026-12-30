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
  type WindPoint,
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
  expect(nearestPoint(40.75, -73.98).id).toBe("nyc-manhattan");
  expect(nearestPoint(40.59, -74.13).id).toBe("nyc-staten-island");
  expect(nearestPoint(38.63, -90.2).id).toBe("stl-downtown");
  expect(nearestPoint(37.76, -122.47).id).toBe("sf-ocean");
  expect(nearestPoint(37.81, -122.27).id).toBe("sf-oakland");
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
  const region = WIND_POINTS.filter((other) => other.city === point.city);
  let failing = true;
  const asked: string[] = [];
  globalThis.fetch = (async (input: string | URL | Request) => {
    const url = String(input);
    asked.push(url);
    if (url.includes("/points/")) {
      return Response.json({
        properties: {
          forecastGridData: `https://grid.invalid/${url.split("/").at(-1)}`,
        },
      });
    } else {
      return failing
        ? new Response(null, { status: 503 })
        : Response.json(GRID);
    }
  }) as typeof fetch;
  console.warn = () => {};
  // One notice per point read, so the whole region has landed after this many.
  const landed = (): Promise<void> =>
    new Promise((resolve) => {
      let left = region.length;
      const stop = subscribeWind(() => {
        left -= 1;
        if (left === 0) {
          stop();
          resolve();
        }
      });
    });
  try {
    let next = landed();
    requestWind(point, START);
    await next;
    expect(getForecast(point)).toBeNull();
    failing = false;
    next = landed();
    requestWind(point, START + 60_000);
    await next;
    for (const other of region) {
      expect(getForecast(other)?.speed[0]).toBe(5);
    }
  } finally {
    globalThis.fetch = realFetch;
    console.warn = realWarn;
  }
  const gridReads = asked.filter((url) =>
    url.startsWith("https://grid.invalid/"),
  );
  expect(gridReads).toHaveLength(2 * region.length);
  // Every point read is one of this region's, never another region's.
  const pointReads = asked.filter((url) =>
    url.startsWith("https://api.weather.gov/points/"),
  );
  for (const url of pointReads) {
    expect(
      region.some((other) =>
        url.endsWith(`${other.lat.toFixed(4)},${other.lng.toFixed(4)}`),
      ),
    ).toBe(true);
  }
});

test("a route asks for three hours of wind, each unknown until a forecast is held", () => {
  expect(ROUTE_WIND_HOURS).toBe(3);
  // A region no other test reads.
  const point = WIND_POINTS.find((other) => other.city === "stl");
  expect(point).toBeDefined();
  expect(routeWinds(point as WindPoint, START, START)).toEqual([
    null,
    null,
    null,
  ]);
});
