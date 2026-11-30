import { expect, test } from "bun:test";
import { GENUS_HEX, genusCss } from "../tree-cover/genus";
import { dotsColor, treeDotsLayer } from "./tree-dots";

test("a dot takes its genus's color, or the one given for them all", () => {
  const byGenus = dotsColor(null);
  for (const id of GENUS_HEX.keys()) {
    expect(byGenus).toContain(genusCss(id));
  }
  expect(treeDotsLayer()).toHaveProperty(["paint", "circle-color"], byGenus);
  expect(dotsColor("#14b8a6")).toBe("#14b8a6");
});
