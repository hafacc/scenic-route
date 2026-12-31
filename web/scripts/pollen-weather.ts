// Daily temperatures for the pollen calendar: past days from RCC-ACIS, the coming week from the NWS.

import { fetchJson } from "./http";
import { meanCelsius } from "./pollen-calendar";
import type { PollenCity } from "./pollen-rules";

// Where each city's temperatures are read: one point near its center.
export const CITY_CENTERS: Readonly<
  Record<PollenCity, { lat: number; lng: number }>
> = {
  nyc: { lat: 40.7306, lng: -73.9866 },
  stl: { lat: 38.627, lng: -90.1994 },
  sf: { lat: 37.77, lng: -122.44 },
  phl: { lat: 39.9526, lng: -75.1652 },
};

// ACIS grid 1, the NRCC interpolated daily grid, which runs to yesterday.
export const ACIS_GRID = "1";
const ACIS_URL = "https://data.rcc-acis.org/GridData";
const NWS_URL = "https://api.weather.gov/points";
const ATTEMPTS = 3;
const TIMEOUT_MS = 60_000;
// Shifts an interval's UTC midpoint to a US local date: a daytime high stays on its day, an
// overnight low lands on the morning it ends.
const LOCAL_SHIFT_MS = 6 * 3_600_000;

interface AcisGrid {
  data?: [string, number, number][];
  error?: string;
}

// Daily mean °C at a point for every day from `start` to `end` (YYYY-MM-DD), in order.
export async function acisMeans(
  { lat, lng }: { lat: number; lng: number },
  start: string,
  end: string,
): Promise<DayMean[]> {
  const params = new URLSearchParams({
    loc: `${lng},${lat}`,
    sdate: start,
    edate: end,
    grid: ACIS_GRID,
    elems: "maxt,mint",
  });
  const grid = await fetchJson<AcisGrid>(`${ACIS_URL}?${params}`, {
    attempts: ATTEMPTS,
    timeoutMs: TIMEOUT_MS,
    check: (value) => {
      if (!value.data) {
        throw new Error(`ACIS: ${value.error ?? "no data"}`);
      }
    },
  });
  return (grid.data ?? []).map(([date, maxF, minF]) => {
    if (!Number.isFinite(maxF) || !Number.isFinite(minF) || maxF < -900) {
      throw new Error(`ACIS: no temperature on ${date}`);
    }
    return { date, meanC: meanCelsius(maxF, minF) };
  });
}

interface GridValues {
  values: { validTime: string; value: number | null }[];
}

/** The NWS grid forecast's temperature layers. */
export interface ForecastGrid {
  properties: { maxTemperature: GridValues; minTemperature: GridValues };
}

// Each value keyed by the local date its interval stands for.
function byDate({ values }: GridValues): Map<string, number> {
  const dates = new Map<string, number>();
  for (const { validTime, value } of values) {
    if (value === null) {
      continue;
    }
    const [start, duration] = validTime.split("/");
    const hours = Number(/PT?(\d+)H/.exec(duration)?.[1] ?? 0);
    const midpoint =
      Date.parse(start) + (hours * 3_600_000) / 2 - LOCAL_SHIFT_MS;
    dates.set(new Date(midpoint).toISOString().slice(0, 10), value);
  }
  return dates;
}

/** A day's mean temperature, °C, on its local date. */
export interface DayMean {
  date: string;
  meanC: number;
}

/** The means alone, February 29 dropped, so day indices line up with the non-leap normal. */
export function nonLeapMeans(days: readonly DayMean[]): number[] {
  return days
    .filter(({ date }) => !date.endsWith("-02-29"))
    .map(({ meanC }) => meanC);
}

/** The grid's whole days from `from` (YYYY-MM-DD) on, at most `days` of them, with their dates. */
export function forecastDays(
  grid: ForecastGrid,
  from: string,
  days: number,
): DayMean[] {
  const highs = byDate(grid.properties.maxTemperature);
  const lows = byDate(grid.properties.minTemperature);
  const means: DayMean[] = [];
  for (let offset = 0; means.length < days; offset += 1) {
    const date = new Date(Date.parse(from) + offset * 86_400_000)
      .toISOString()
      .slice(0, 10);
    const high = highs.get(date);
    const low = lows.get(date);
    if (high === undefined || low === undefined) {
      break;
    }
    means.push({ date, meanC: (high + low) / 2 });
  }
  return means;
}

// Daily mean °C for the forecast's whole days from `from` (YYYY-MM-DD) on, at most `days` of them.
export async function forecastMeans(
  { lat, lng }: { lat: number; lng: number },
  from: string,
  days: number,
): Promise<DayMean[]> {
  const point = await fetchJson<{ properties: { forecastGridData: string } }>(
    `${NWS_URL}/${lat.toFixed(4)},${lng.toFixed(4)}`,
    { attempts: ATTEMPTS, timeoutMs: TIMEOUT_MS },
  );
  const grid = await fetchJson<ForecastGrid>(
    point.properties.forecastGridData,
    { attempts: ATTEMPTS, timeoutMs: TIMEOUT_MS },
  );
  return forecastDays(grid, from, days);
}
