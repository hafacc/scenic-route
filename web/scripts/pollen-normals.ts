// Writes scripts/pollen-normals.json: each city's mean running heat sum by day of year over
// 2011-2025, from RCC-ACIS at its center. Run once; the daily job reads the committed file.

import { writeFile } from "node:fs/promises";
import { join } from "node:path";
import { normalCurve, withoutLeapDay } from "./pollen-calendar";
import type { PollenCity } from "./pollen-rules";
import { ACIS_GRID, acisMeans, CITY_CENTERS } from "./pollen-weather";

export const FIRST_YEAR = 2011;
export const LAST_YEAR = 2025;
export const NORMALS_FILE = join(import.meta.dirname, "pollen-normals.json");

// The committed file.
export interface PollenNormals {
  version: 1;
  years: [number, number];
  grid: string;
  baseC: number;
  cities: Record<PollenCity, { lat: number; lng: number; curve: number[] }>;
}

async function cityCurve(city: PollenCity): Promise<number[]> {
  const days = await acisMeans(
    CITY_CENTERS[city],
    `${FIRST_YEAR}-01-01`,
    `${LAST_YEAR}-12-31`,
  );
  const years: number[][] = [];
  for (let year = FIRST_YEAR; year <= LAST_YEAR; year += 1) {
    const means = days
      .filter(({ date }) => date.startsWith(`${year}-`))
      .map(({ meanC }) => meanC);
    years.push(withoutLeapDay(means));
  }
  return normalCurve(years).map((heat) => Math.round(heat * 10) / 10);
}

if (import.meta.main) {
  const cities = {} as PollenNormals["cities"];
  for (const city of Object.keys(CITY_CENTERS) as PollenCity[]) {
    const curve = await cityCurve(city);
    cities[city] = { ...CITY_CENTERS[city], curve };
    console.log(
      `${city}: ${curve.length} days, heat by Apr 1 ${curve[89]}, by Jun 1 ${curve[151]}, year ${curve.at(-1)}`,
    );
  }
  const normals: PollenNormals = {
    version: 1,
    years: [FIRST_YEAR, LAST_YEAR],
    grid: ACIS_GRID,
    baseC: 5,
    cities,
  };
  await writeFile(NORMALS_FILE, `${JSON.stringify(normals)}\n`);
  console.log(`wrote ${NORMALS_FILE}`);
}
