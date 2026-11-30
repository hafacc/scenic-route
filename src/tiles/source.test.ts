import { expect, test } from "bun:test";
import { GLYPHS_URL, parseScenicUrl, tileTemplate } from "./source";

test("a tile URL names its source and coordinates", () => {
  const url = tileTemplate("walks-2")
    .replace("{z}", "16")
    .replace("{x}", "19300")
    .replace("{y}", "24630");
  expect(parseScenicUrl(url)).toEqual({
    kind: "tile",
    sourceId: "walks-2",
    coords: { x: 19300, y: 24630, z: 16 },
  });
});

test("a vector source drawn again asks for the same tile under a new URL", () => {
  const url = tileTemplate("walks", 3)
    .replace("{z}", "12")
    .replace("{x}", "1206")
    .replace("{y}", "1539");
  expect(url).not.toBe(
    tileTemplate("walks")
      .replace("{z}", "12")
      .replace("{x}", "1206")
      .replace("{y}", "1539"),
  );
  expect(parseScenicUrl(url)).toEqual({
    kind: "tile",
    sourceId: "walks",
    coords: { x: 1206, y: 1539, z: 12 },
  });
});

test("a glyph URL keeps its font stack and range", () => {
  const url = GLYPHS_URL.replace("{fontstack}", "Noto Sans Regular").replace(
    "{range}",
    "0-255",
  );
  expect(parseScenicUrl(url)).toEqual({
    kind: "glyphs",
    path: "Noto Sans Regular/0-255.pbf",
  });
});

test("anything else is not ours", () => {
  expect(parseScenicUrl("scenic://canopy/1/2")).toBeNull();
  expect(parseScenicUrl("scenic://canopy/a/b/c")).toBeNull();
  expect(parseScenicUrl("https://example.com/canopy/1/2/3")).toBeNull();
});
