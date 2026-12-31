import { expect, test } from "bun:test";
import { contrast } from "../overlays/line-colors";
import { lensIconSvg } from "./favicon";
import { LENSES } from "./lenses";

const DARK_TILE = "#0d1a14";

test("by day the north leaf is the lens's own color", () => {
  for (const { color } of LENSES) {
    expect(lensIconSvg(color, "light")).toContain(`<path fill="${color}"`);
  }
});

test("every lens's north leaf reads on the dark tile", () => {
  for (const { color } of LENSES) {
    const svg = lensIconSvg(color, "dark");
    const northLeaf = [...svg.matchAll(/<path fill="(#[0-9a-f]{6})"/g)].at(-1);
    expect(svg).toContain(
      `<rect width="100" height="100" rx="22" fill="${DARK_TILE}"/>`,
    );
    expect(contrast(northLeaf?.[1] ?? DARK_TILE, DARK_TILE)).toBeGreaterThan(5);
  }
});
