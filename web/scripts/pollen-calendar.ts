// This year's flowering dates from heat sums: each typical date is the heat the normal year has
// reached by then, and this year's date is the day this year's curve reaches the same heat.

import { BAY_AREA, type PollenCity } from "./pollen-rules";

// [start, peak, end] as non-leap days of the year, January 1 = 1.
export type Season = [number, number, number];

// Degree days count above this daily mean.
export const BASE_C = 5;
export const DAYS_IN_YEAR = 365;

// One day's mean in °C from a max and min in °F, as ACIS reports them.
export function meanCelsius(maxF: number, minF: number): number {
  return ((maxF + minF) / 2 - 32) * (5 / 9);
}

// One day's degree days above the base.
export function degreeDays(meanC: number): number {
  return Math.max(0, meanC - BASE_C);
}

// The running heat sum: entry d is the sum through day d + 1.
export function cumulative(increments: readonly number[]): number[] {
  let sum = 0;
  return increments.map((increment) => {
    sum += increment;
    return sum;
  });
}

// A day's increments from a running sum.
export function increments(curve: readonly number[]): number[] {
  return curve.map(
    (value, index) => value - (index === 0 ? 0 : curve[index - 1]),
  );
}

// The mean running heat sum by day of year over whole years of daily means; February 29 is dropped.
export function normalCurve(years: readonly (readonly number[])[]): number[] {
  const sums = Array.from({ length: DAYS_IN_YEAR }, () => 0);
  for (const means of years) {
    const curve = cumulative(withoutLeapDay(means).map(degreeDays));
    for (let day = 0; day < DAYS_IN_YEAR; day += 1) {
      sums[day] += curve[day];
    }
  }
  return sums.map((sum) => sum / years.length);
}

// A leap year's 366 daily values as 365, without February 29 (index 59).
export function withoutLeapDay<Value>(values: readonly Value[]): Value[] {
  return values.length === DAYS_IN_YEAR + 1
    ? [...values.slice(0, 59), ...values.slice(60)]
    : [...values];
}

// This year's running heat sum: observed days, then the forecast, then the normal year's increments.
export function thisYearCurve(
  observed: readonly number[],
  forecast: readonly number[],
  normal: readonly number[],
): number[] {
  const known = [...observed, ...forecast]
    .map(degreeDays)
    .slice(0, DAYS_IN_YEAR);
  const tail = increments(normal).slice(known.length);
  return cumulative([...known, ...tail]);
}

// The first day the curve reaches `heat`, or null if it never does.
function dayReaching(curve: readonly number[], heat: number): number | null {
  const index = curve.findIndex((value) => value >= heat);
  return index < 0 ? null : index + 1;
}

// One day moved to the day this year reaches the heat the normal year has on it; a day before any
// heat has built up keeps its date.
export function shiftDay(
  day: number,
  normal: readonly number[],
  curve: readonly number[],
): number {
  const threshold = normal[day - 1];
  return threshold <= 0 ? day : (dayReaching(curve, threshold) ?? day);
}

// A typical season moved to this year, keeping start < peak < end.
export function shiftSeason(
  [start, peak, end]: Season,
  normal: readonly number[],
  curve: readonly number[],
): Season {
  const shiftedStart = shiftDay(start, normal, curve);
  const shiftedPeak = Math.max(shiftDay(peak, normal, curve), shiftedStart + 1);
  const shiftedEnd = Math.max(shiftDay(end, normal, curve), shiftedPeak + 1);
  return [shiftedStart, shiftedPeak, shiftedEnd];
}

// Every key's dates this year; the Bay Area's mild winters break heat sums, so its stay typical.
export function seasonsThisYear(
  city: PollenCity,
  typical: Readonly<Record<string, Season>>,
  normal: readonly number[],
  curve: readonly number[],
): Record<string, Season> {
  return Object.fromEntries(
    Object.entries(typical).map(([key, season]) => [
      key,
      city === BAY_AREA ? [...season] : shiftSeason(season, normal, curve),
    ]),
  );
}
