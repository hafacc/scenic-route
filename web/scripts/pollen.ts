// update-pollen: this year's flowering dates per city, written to public/pollen/<city>.json.
// A failed read keeps yesterday's file and exits 0 with a warning; a first run without one writes
// the typical dates.

import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { readManifest } from "./manifest";
import {
  cumulative,
  degreeDays,
  type Season,
  seasonsThisYear,
  thisYearCurve,
} from "./pollen-calendar";
import type { PollenNormals } from "./pollen-normals";
import { BAY_AREA, type PollenCity } from "./pollen-rules";
import {
  acisMeans,
  CITY_CENTERS,
  forecastMeans,
  nonLeapMeans,
} from "./pollen-weather";

const OUT_DIR = join(import.meta.dirname, "..", "public", "pollen");
const NORMALS = join(import.meta.dirname, "pollen-normals.json");
const FORECAST_DAYS = 7;

// The feed a city's client reads; layout in scripts/README.md.
export interface PollenFeed {
  version: 1;
  city: string;
  year: number;
  generated: string; // YYYY-MM-DD
  heatSum: number; // degree days above 5 °C, January 1 to yesterday
  normalHeatSum: number; // the 2011-2025 mean to the same day
  dates: Record<string, Season>;
}

function isoDate(time: number): string {
  return new Date(time).toISOString().slice(0, 10);
}

function round(value: number): number {
  return Math.round(value * 10) / 10;
}

async function feedFor(
  city: PollenCity,
  typical: Record<string, Season>,
  normal: readonly number[],
  today: string,
): Promise<PollenFeed> {
  const year = Number(today.slice(0, 4));
  const yesterday = isoDate(Date.parse(today) - 86_400_000);
  const observed =
    yesterday.startsWith(`${year}-`) && city !== BAY_AREA
      ? await acisMeans(CITY_CENTERS[city], `${year}-01-01`, yesterday)
      : [];
  const means = nonLeapMeans(observed);
  const forecast = nonLeapMeans(
    city === BAY_AREA
      ? []
      : await forecastMeans(CITY_CENTERS[city], today, FORECAST_DAYS),
  );
  const curve = thisYearCurve(means, forecast, normal);
  const heatSum = cumulative(means.map(degreeDays)).at(-1) ?? 0;
  return {
    version: 1,
    city,
    year,
    generated: today,
    heatSum: round(heatSum),
    normalHeatSum: means.length === 0 ? 0 : normal[means.length - 1],
    dates: seasonsThisYear(city, typical, normal, curve),
  };
}

async function existing(path: string): Promise<PollenFeed | null> {
  try {
    return JSON.parse(await readFile(path, "utf8")) as PollenFeed;
  } catch {
    return null;
  }
}

if (import.meta.main) {
  const manifest = await readManifest();
  const normals = JSON.parse(await readFile(NORMALS, "utf8")) as PollenNormals;
  const today = isoDate(Date.now());
  await mkdir(OUT_DIR, { recursive: true });
  for (const entry of manifest.cities) {
    const pollen = entry.field.pollen;
    if (!pollen) {
      continue;
    }
    const city = entry.id as PollenCity;
    const typical = Object.fromEntries(
      pollen.slots.map((slot) => [slot.key, [...slot.typical] as Season]),
    );
    const path = join(OUT_DIR, `${city}.json`);
    let feed: PollenFeed;
    try {
      feed = await feedFor(city, typical, normals.cities[city].curve, today);
    } catch (error) {
      const kept = await existing(path);
      if (kept) {
        console.warn(
          `update-pollen: ${city}: ${(error as Error).message}; kept the file from ${kept.generated}`,
        );
        continue;
      }
      console.warn(
        `update-pollen: ${city}: ${(error as Error).message}; wrote the typical dates`,
      );
      feed = {
        version: 1,
        city,
        year: Number(today.slice(0, 4)),
        generated: today,
        heatSum: 0,
        normalHeatSum: 0,
        dates: typical,
      };
    }
    await writeFile(path, `${JSON.stringify(feed)}\n`);
    const shifts = Object.entries(feed.dates)
      .map(([key, [, peak]]) => `${key} ${peak - typical[key][1]}`)
      .join(", ");
    console.log(
      `update-pollen: ${city}: heat ${feed.heatSum} vs normal ${feed.normalHeatSum}; peak shift in days: ${shifts}`,
    );
  }
}
