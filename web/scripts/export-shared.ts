// Writes shared/fixtures/ from the TypeScript sources, for the native apps; `bun run export-shared`.
// The golden routes need the local graphs, so they have their own script (scripts/golden-routes.ts).

import { CITIES } from "../src/cities";
import * as glyphs from "../src/icons/glyphs";
import type { IconData, IconSpec } from "../src/icons/types";
import {
  ALL_FACTORS,
  cityFactors,
  DEFAULT_LENS,
  DEFAULT_TOGGLES,
  effectiveWeights,
  FAMILIAR_VALUES,
  HILLS_VALUES,
  LENS_EXTRAS,
  LENSES,
  SUN_VALUES,
  type Toggles,
} from "../src/lenses/lenses";
import { OVERLAYS } from "../src/overlays/registry";
import { FACTORS, UNCHIPPED } from "../src/routing/factors";
import manifest from "../src/tree-cover/manifest.json";
import { exportUrlState } from "./export-url-state";
import { exportWalks } from "./export-walks";
import { writeFixture } from "./shared-json";

const GLYPH_NAMES = new Map<IconData, string>(
  Object.entries(glyphs).map(([name, glyph]) => [glyph, name]),
);

/** The react-icons name of a glyph, which the apps map to their own symbol. */
function iconName(icon: IconSpec): string {
  const name = GLYPH_NAMES.get(icon.glyph);
  if (name === undefined) {
    throw new Error("a glyph that src/icons/glyphs.ts does not export");
  }
  return name;
}

function toggleWeights<Key extends "sun" | "hills" | "familiar">(
  toggle: Key,
  values: readonly Toggles[Key][],
  factor: "shade" | "hill" | "familiar",
): Record<string, number> {
  return Object.fromEntries(
    values.map((value) => [
      value,
      effectiveWeights(
        DEFAULT_LENS,
        { ...DEFAULT_TOGGLES, [toggle]: value },
        ALL_FACTORS,
      )[factor],
    ]),
  );
}

/** The lenses, their weights and the switches every lens shares. */
export function lensesFixture(): unknown {
  return {
    default: DEFAULT_LENS.id,
    extras: LENS_EXTRAS,
    lenses: LENSES.map((lens) => ({
      ...lens,
      seasonal: lens.seasonal ?? false,
      // What the router is handed with every factor available and the switches at their defaults.
      effectiveWeights: effectiveWeights(lens, DEFAULT_TOGGLES, ALL_FACTORS),
    })),
    toggles: {
      defaults: DEFAULT_TOGGLES,
      ferries: { values: [true, false], gate: "allowFerries" },
      familiar: {
        values: FAMILIAR_VALUES,
        weight: toggleWeights("familiar", FAMILIAR_VALUES, "familiar"),
      },
      hills: {
        values: HILLS_VALUES,
        weight: toggleWeights("hills", HILLS_VALUES, "hill"),
      },
      sun: {
        values: SUN_VALUES,
        weight: toggleWeights("sun", SUN_VALUES, "shade"),
      },
    },
  };
}

/**
 * The routing factors: each one's scale for the router, the overlay its region must offer, and
 * the face and chip rule the lens route cards give its share.
 */
export function factorsFixture(): unknown {
  return {
    factors: FACTORS.map((factor) => ({
      key: factor.key,
      label: factor.label,
      icon: iconName(factor.icon),
      max: factor.max,
      color: factor.color,
      overlay: factor.overlay,
      chip: !UNCHIPPED.has(factor.key),
    })),
  };
}

/** The name and swatch of every layer a lens or its extras show, for the apps' lens key. */
export function overlaysFixture(): unknown {
  const shown = new Set([
    ...LENSES.flatMap((lens) => lens.overlays),
    ...LENS_EXTRAS,
  ]);
  return {
    overlays: OVERLAYS.filter((overlay) => shown.has(overlay.id)).map(
      (overlay) => ({
        id: overlay.id,
        label:
          typeof overlay.label === "string"
            ? overlay.label
            : Object.fromEntries(
                CITIES.map((city) => [
                  city.id,
                  (overlay.label as (of: typeof city) => string)(city),
                ]),
              ),
        swatch:
          overlay.swatch === null
            ? null
            : { light: overlay.swatch("light"), dark: overlay.swatch("dark") },
      }),
    ),
  };
}

/** The regions, each with its layers and the factors it can answer before its graph loads. */
export function citiesFixture(): unknown {
  return {
    manifestVersion: manifest.version,
    cities: CITIES.map((city) => ({
      ...city,
      factors: cityFactors(city),
    })),
  };
}

if (import.meta.main) {
  const written = [
    await writeFixture("lenses.json", lensesFixture()),
    await writeFixture("factors.json", factorsFixture()),
    await writeFixture("overlays.json", overlaysFixture()),
    await writeFixture("cities.json", citiesFixture()),
    await writeFixture("url-state.json", exportUrlState()),
    await writeFixture("walks.json", exportWalks()),
  ];
  for (const path of written) {
    console.log(`wrote ${path}`);
  }
}
