// The hourly wind forecast the pollen tail leans on, read by the browser from the National Weather
// Service at fixed points and kept for the hour. A region's points are always read together, so the
// requests say which region is open and nothing finer about where the reader is or is looking.

/** A fixed place the forecast is read for. */
export interface WindPoint {
  id: string;
  /** The city whose points are read with this one. */
  city: string;
  lat: number;
  lng: number;
}

/** The forecast points, spread over each region where shore, river and hills turn the wind. */
export const WIND_POINTS: readonly WindPoint[] = [
  { id: "nyc-manhattan", city: "nyc", lat: 40.7306, lng: -73.9866 },
  { id: "nyc-bronx", city: "nyc", lat: 40.85, lng: -73.89 },
  { id: "nyc-queens", city: "nyc", lat: 40.73, lng: -73.82 },
  { id: "nyc-brooklyn", city: "nyc", lat: 40.65, lng: -73.95 },
  { id: "nyc-staten-island", city: "nyc", lat: 40.58, lng: -74.15 },
  { id: "stl-downtown", city: "stl", lat: 38.627, lng: -90.1994 },
  { id: "stl-forest-park", city: "stl", lat: 38.637, lng: -90.285 },
  { id: "stl-county", city: "stl", lat: 38.64, lng: -90.4 },
  { id: "stl-north", city: "stl", lat: 38.73, lng: -90.27 },
  { id: "stl-east", city: "stl", lat: 38.62, lng: -90.1 },
  { id: "sf-ocean", city: "sf", lat: 37.76, lng: -122.48 },
  { id: "sf-downtown", city: "sf", lat: 37.785, lng: -122.405 },
  { id: "sf-oakland", city: "sf", lat: 37.8044, lng: -122.2712 },
  { id: "sf-berkeley", city: "sf", lat: 37.87, lng: -122.27 },
  { id: "sf-san-leandro", city: "sf", lat: 37.72, lng: -122.16 },
  { id: "phl-center", city: "phl", lat: 39.9526, lng: -75.1652 },
  { id: "phl-west", city: "phl", lat: 39.96, lng: -75.22 },
  { id: "phl-northwest", city: "phl", lat: 40.06, lng: -75.21 },
  { id: "phl-northeast", city: "phl", lat: 40.06, lng: -75.04 },
  { id: "phl-south", city: "phl", lat: 39.91, lng: -75.15 },
];

/** One hour's wind: the compass bearing it blows from, and its speed in m/s. */
export interface Wind {
  fromDeg: number;
  speed: number;
}

/** Hourly wind from `startMs`, one entry per hour; NaN where the forecast says nothing. */
export interface WindForecast {
  startMs: number;
  fromDeg: number[];
  speed: number[];
}

const API = "https://api.weather.gov";
const HOUR_MS = 60 * 60 * 1000;
// The forecast reaches about a week; a date past that is answered with no wind, not a guess.
const HORIZON_MS = 7 * 24 * HOUR_MS;
// Calm air below this leaves the pollen by its trees; the tail is full from FULL_WIND up.
const CALM_WIND = 1;
const FULL_WIND = 5;
const KMH_PER_MS = 3.6;
const GRID_KEY = (point: WindPoint): string =>
  `scenic-route:nws-grid:${point.id}`;

/** The forecast point nearest a place, by distance on the ground. */
export function nearestPoint(lat: number, lng: number): WindPoint {
  let best = WIND_POINTS[0];
  let bestDistance = Number.POSITIVE_INFINITY;
  for (const point of WIND_POINTS) {
    const north = point.lat - lat;
    const east = (point.lng - lng) * Math.cos((lat * Math.PI) / 180);
    const distance = north * north + east * east;
    if (distance < bestDistance) {
      best = point;
      bestDistance = distance;
    }
  }
  return best;
}

/** The tail's weight for a wind speed: 0 in calm air, rising to 1 at 5 m/s, flat above. */
export function tailWeight(speed: number): number {
  return Math.min(
    1,
    Math.max(0, (speed - CALM_WIND) / (FULL_WIND - CALM_WIND)),
  );
}

/** An ISO 8601 `validTime`, "start/duration", as its start and whole hours; null if unreadable. */
export function expandValidTime(
  validTime: string,
): { startMs: number; hours: number } | null {
  const [start, duration] = validTime.split("/");
  const startMs = Date.parse(start);
  const match = /^P(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?)?$/.exec(
    duration ?? "",
  );
  if (Number.isNaN(startMs) || match === null) {
    return null;
  }
  const [, days, hours, minutes] = match.map((part) => Number(part ?? 0));
  const total = days * 24 + hours + Math.ceil(minutes / 60);
  return total > 0 ? { startMs, hours: total } : null;
}

interface GridLayer {
  uom?: string;
  values?: { validTime: string; value: number | null }[];
}

function hourly(layer: GridLayer | undefined): Map<number, number> {
  const byHour = new Map<number, number>();
  for (const { validTime, value } of layer?.values ?? []) {
    const span = validTime ? expandValidTime(validTime) : null;
    if (span === null || value === null || !Number.isFinite(value)) {
      continue;
    }
    const first = Math.floor(span.startMs / HOUR_MS);
    for (let hour = 0; hour < span.hours; hour++) {
      byHour.set(first + hour, value);
    }
  }
  return byHour;
}

/** The grid forecast's wind layers as hourly arrays; null when it carries no wind. */
export function parseGrid(json: unknown): WindForecast | null {
  const properties = (
    json as {
      properties?: { windDirection?: GridLayer; windSpeed?: GridLayer };
    } | null
  )?.properties;
  const direction = hourly(properties?.windDirection);
  const speedLayer = properties?.windSpeed;
  const speed = hourly(speedLayer);
  // The grid reports km/h; anything else is taken to be m/s already.
  const perMs = speedLayer?.uom?.endsWith("km_h-1") ? 1 / KMH_PER_MS : 1;
  const hours = [...direction.keys()].filter((hour) => speed.has(hour));
  if (hours.length === 0) {
    return null;
  }
  const first = Math.min(...hours);
  const last = Math.max(...hours);
  const forecast: WindForecast = {
    startMs: first * HOUR_MS,
    fromDeg: [],
    speed: [],
  };
  for (let hour = first; hour <= last; hour++) {
    forecast.fromDeg.push(direction.get(hour) ?? Number.NaN);
    forecast.speed.push(
      speed.has(hour) ? (speed.get(hour) ?? 0) * perMs : Number.NaN,
    );
  }
  return forecast;
}

/** The wind at an instant; null outside the forecast or more than a week past `nowMs`. */
export function windAt(
  forecast: WindForecast | null,
  timeMs: number,
  nowMs: number,
): Wind | null {
  if (forecast === null || timeMs - nowMs > HORIZON_MS) {
    return null;
  }
  const hour = Math.floor((timeMs - forecast.startMs) / HOUR_MS);
  const fromDeg = forecast.fromDeg[hour];
  const speed = forecast.speed[hour];
  return hour < 0 ||
    hour >= forecast.fromDeg.length ||
    Number.isNaN(fromDeg) ||
    Number.isNaN(speed)
    ? null
    : { fromDeg, speed };
}

function readStored(key: string): string | null {
  try {
    return globalThis.localStorage?.getItem(key) ?? null;
  } catch {
    return null;
  }
}

function writeStored(key: string, value: string | null): void {
  try {
    if (value === null) {
      globalThis.localStorage?.removeItem(key);
    } else {
      globalThis.localStorage?.setItem(key, value);
    }
  } catch {
    // Blocked storage only costs one more lookup next session.
  }
}

/** The point's grid forecast URL, from storage or asked of the points service once. */
async function gridUrl(point: WindPoint, load: typeof fetch): Promise<string> {
  const stored = readStored(GRID_KEY(point));
  if (stored !== null) {
    return stored;
  } else {
    const response = await load(
      `${API}/points/${point.lat.toFixed(4)},${point.lng.toFixed(4)}`,
    );
    if (!response.ok) {
      throw new Error(`weather.gov points: ${response.status}`);
    }
    const url = (
      (await response.json()) as { properties?: { forecastGridData?: string } }
    ).properties?.forecastGridData;
    if (typeof url !== "string") {
      throw new Error("weather.gov points: no grid forecast");
    }
    writeStored(GRID_KEY(point), url);
    return url;
  }
}

/** The point's hourly forecast; a grid URL that has moved (404) is looked up again once. */
export async function fetchWind(
  point: WindPoint,
  load: typeof fetch = fetch,
): Promise<WindForecast | null> {
  let response = await load(await gridUrl(point, load));
  if (response.status === 404) {
    writeStored(GRID_KEY(point), null);
    response = await load(await gridUrl(point, load));
  }
  if (!response.ok) {
    throw new Error(`weather.gov grid: ${response.status}`);
  }
  return parseGrid(await response.json());
}

interface Held {
  forecast: WindForecast | null;
  readAt: number;
}

const held = new Map<string, Held>();
const reading = new Set<string>();
const listeners = new Set<() => void>();
let mapPoint: WindPoint = WIND_POINTS[0];

/** Reads the forecast of every point in `point`'s region that this session hasn't read within the hour. */
export function requestWind(point: WindPoint, nowMs = Date.now()): void {
  for (const sibling of WIND_POINTS) {
    if (sibling.city === point.city) {
      requestOne(sibling, nowMs);
    }
  }
}

function requestOne(point: WindPoint, nowMs: number): void {
  const last = held.get(point.id);
  if (reading.has(point.id) || (last && nowMs - last.readAt < HOUR_MS)) {
    return;
  }
  reading.add(point.id);
  fetchWind(point)
    .then(
      (forecast) => {
        held.set(point.id, { forecast, readAt: nowMs });
      },
      // The old forecast and its read time stand, so the next ask reads again.
      (error: unknown) => {
        console.warn("wind forecast unavailable:", error);
      },
    )
    .then(() => {
      reading.delete(point.id);
      notify();
    });
}

function notify(): void {
  for (const listener of listeners) {
    listener();
  }
}

/** The forecast this session holds for a point, or null. */
export function getForecast(point: WindPoint): WindForecast | null {
  return held.get(point.id)?.forecast ?? null;
}

/** Calls `listener` when a forecast lands or the map's point changes; returns the unsubscribe. */
export function subscribeWind(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** The point the map's center is nearest, which the layer and its legend both read. */
export function getMapWindPoint(): WindPoint {
  return mapPoint;
}

/** Moves the map's point, telling listeners only when it changes. */
export function setMapWindPoint(point: WindPoint): void {
  if (point.id !== mapPoint.id) {
    mapPoint = point;
    notify();
  }
}

/** A `?wind=<from degrees>,<m/s>` override, read only under `vite dev`; null otherwise. */
export function devWind(): Wind | null {
  const env = (import.meta as { env?: { DEV?: boolean } }).env;
  if (env?.DEV !== true || typeof location === "undefined") {
    return null;
  }
  const asked = new URLSearchParams(location.search).get("wind");
  const [fromDeg, speed] = (asked ?? "").split(",").map(Number);
  return asked !== null && Number.isFinite(fromDeg) && Number.isFinite(speed)
    ? { fromDeg, speed }
    : null;
}

/** The map's wind at an instant: the dev override, else the forecast at the map's point. */
export function mapWindAt(timeMs: number, nowMs = Date.now()): Wind | null {
  return devWind() ?? windAt(getForecast(mapPoint), timeMs, nowMs);
}

/** Hours of wind a route request carries: the departure's and the two after it. */
export const ROUTE_WIND_HOURS = 3;

/** The wind at a point for the hour a walk departs in and the next two; null where unknown. */
export function routeWinds(
  point: WindPoint,
  departMs: number,
  nowMs = Date.now(),
): (Wind | null)[] {
  const override = devWind();
  return Array.from(
    { length: ROUTE_WIND_HOURS },
    (_, hour) =>
      override ?? windAt(getForecast(point), departMs + hour * HOUR_MS, nowMs),
  );
}

const COMPASS = [
  "north",
  "northeast",
  "east",
  "southeast",
  "south",
  "southwest",
  "west",
  "northwest",
] as const;
const MPH_PER_MS = 2.23694;

/** The legend's line for a wind, in the reader's words. */
export function windLine(wind: Wind | null): string {
  if (wind === null) {
    return "No wind forecast for this time";
  } else if (tailWeight(wind.speed) === 0) {
    return "Calm air: pollen stays near its trees";
  } else {
    const sector = Math.round((((wind.fromDeg % 360) + 360) % 360) / 45) % 8;
    const mph = Math.round(wind.speed * MPH_PER_MS);
    return `Wind from the ${COMPASS[sector]}, ${mph} mph`;
  }
}
