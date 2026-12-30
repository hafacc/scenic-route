import { expect, test } from "bun:test";
import { strokeWidth } from "./strokes";

test("a path line is as wide as the street-score lines from z14 in, and one width on the ground further out", () => {
  expect(strokeWidth(15)).toBeCloseTo(2.61, 2);
  expect(strokeWidth(17)).toBeCloseTo(4.55, 2);
  expect(strokeWidth(14)).toBeCloseTo(1.98, 2);
  expect(strokeWidth(13)).toBeCloseTo(0.99, 2);
  expect(strokeWidth(12)).toBe(strokeWidth(13) / 2);
  expect(strokeWidth(11)).toBe(strokeWidth(14) / 8);
});
