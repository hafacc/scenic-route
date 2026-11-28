import { expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { CACHE_DIR } from "./cache";
import type { CityTreeRow } from "./stl";
import {
  genusOfCommonName,
  genusOfLatinName,
  isStandingTree,
  STL_COMMON_GENUS,
} from "./stl-genus";

test("every genus is a single capitalized Latin name, or blank for an unnamed tree", () => {
  const malformed = Object.entries(STL_COMMON_GENUS).filter(
    ([, genus]) => genus !== "" && !/^[A-Z][a-z]+$/.test(genus),
  );
  expect(malformed).toEqual([]);
});

test("names are looked up trimmed, and the register's unknowns read as blank", () => {
  expect(genusOfCommonName("Serviceberry ")).toBe("Amelanchier");
  expect(genusOfCommonName("Unknown")).toBe("");
  expect(genusOfCommonName(null)).toBe("");
  expect(genusOfCommonName("Baobab")).toBeNull();
});

test("vacant sites and stumps are not trees, by name or by condition", () => {
  expect(isStandingTree("Vacant site small", "N/A")).toBe(false);
  expect(isStandingTree("Maple, Red", "Stump")).toBe(false);
  expect(isStandingTree("stump", null)).toBe(false);
  expect(isStandingTree("Maple, Red", "Dead")).toBe(true);
});

test("a Latin name gives its genus; placeholders give none", () => {
  expect(genusOfLatinName("Acer saccharinum")).toBe("Acer");
  expect(genusOfLatinName("magnolia")).toBe("Magnolia");
  expect(genusOfLatinName("× Cuprocyparis leylandii")).toBe("Cuprocyparis");
  expect(genusOfLatinName("Platycladus orientalis")).toBe("Thuja");
  expect(genusOfLatinName("Sophora japonica 'Regent'")).toBe("Styphnolobium");
  expect(genusOfLatinName("Sophora toromiro")).toBe("Sophora");
  expect(genusOfLatinName("Vacant Planting Site - Large")).toBeNull();
  expect(genusOfLatinName("Other Tree")).toBeNull();
  expect(genusOfLatinName("stump")).toBeNull();
  expect(genusOfLatinName("unknown")).toBeNull();
  expect(genusOfLatinName(" ")).toBeNull();
  expect(genusOfLatinName(null)).toBeNull();
});

// The register as last fetched; absent on a fresh checkout, where the fetch itself throws instead.
const cachedRegister = (() => {
  try {
    const file = readdirSync(CACHE_DIR).find(
      (name) => name.startsWith("stl-city-trees.") && name.endsWith(".bin"),
    );
    return file === undefined ? null : join(CACHE_DIR, file);
  } catch {
    return null;
  }
})();

test.skipIf(cachedRegister === null)(
  "every standing tree's common name in the register has a genus",
  () => {
    const { features } = JSON.parse(
      readFileSync(cachedRegister as string, "utf-8"),
    ) as { features: { properties: CityTreeRow | null }[] };
    const missing = new Set<string>();
    for (const { properties } of features) {
      const row = properties ?? {};
      if (
        isStandingTree(row.COMMON, row.CONDITION) &&
        genusOfCommonName(row.COMMON) === null
      ) {
        missing.add(row.COMMON ?? "");
      }
    }
    expect([...missing]).toEqual([]);
  },
);
