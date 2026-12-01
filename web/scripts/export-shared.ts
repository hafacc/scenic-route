// Writes shared/fixtures/ and shared/basemap/ from the TypeScript sources, for the native apps; `bun run export-shared`.
// The golden routes need the local graphs, so they have their own script (scripts/golden-routes.ts).

import { writeFile } from "node:fs/promises";
import { join } from "node:path";
import colors from "tailwindcss/colors";
import { CITIES, CITY_ZOOM } from "../src/cities";
import { CITY_SOURCES, SHARED_SOURCES } from "../src/credits";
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
import { FACTORS, GATES, UNCHIPPED } from "../src/routing/factors";
import manifest from "../src/tree-cover/manifest.json";
import { exportBasemap } from "./export-basemap";
import { exportUrlState } from "./export-url-state";
import { exportWalks } from "./export-walks";
import { SHARED_DIR, stableJson, writeFixture } from "./shared-json";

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

// The switch sets every lens is recorded under, as the apps offer them.
const WEIGHT_TOGGLES: readonly Partial<Toggles>[] = [
  {},
  { sun: "sun" },
  { sun: "shade", hills: "none" },
  { ferries: false },
];

/** What `effectiveWeights` gives each lens in each region under each switch set. */
function weightCases(): unknown[] {
  return LENSES.flatMap((lens) =>
    CITIES.flatMap((city) =>
      WEIGHT_TOGGLES.map((toggles) => ({
        lens: lens.id,
        city: city.id,
        toggles,
        weights: effectiveWeights(
          lens,
          { ...DEFAULT_TOGGLES, ...toggles },
          cityFactors(city),
        ),
      })),
    ),
  );
}

// OKLab's linear-sRGB matrix, for Tailwind's oklch() palette.
function oklchHex(text: string): string {
  const match = /^oklch\(([\d.]+)% ([\d.]+) ([\d.]+)\)$/.exec(text);
  if (match === null) {
    throw new Error(`not an oklch() color: ${text}`);
  }
  const lightness = Number(match[1]) / 100;
  const chroma = Number(match[2]);
  const hue = (Number(match[3]) * Math.PI) / 180;
  const labA = chroma * Math.cos(hue);
  const labB = chroma * Math.sin(hue);
  const long = (lightness + 0.3963377774 * labA + 0.2158037573 * labB) ** 3;
  const medium = (lightness - 0.1055613458 * labA - 0.0638541728 * labB) ** 3;
  const short = (lightness - 0.0894841775 * labA - 1.291485548 * labB) ** 3;
  const linear = [
    4.0767416621 * long - 3.3077115913 * medium + 0.2309699292 * short,
    -1.2684380046 * long + 2.6097574011 * medium - 0.3413193965 * short,
    -0.0041960863 * long - 0.7034186147 * medium + 1.707614701 * short,
  ];
  return `#${linear
    .map((channel) => {
      const clamped = Math.min(1, Math.max(0, channel));
      const encoded =
        clamped <= 0.0031308
          ? 12.92 * clamped
          : 1.055 * clamped ** (1 / 2.4) - 0.055;
      return Math.round(encoded * 255)
        .toString(16)
        .padStart(2, "0");
    })
    .join("")}`;
}

// One Tailwind text class: `text-teal-600` or `text-[#8e6704]`.
function textClassHex(name: string): string {
  const arbitrary = /^text-\[(#[0-9a-f]{6})\]$/i.exec(name);
  if (arbitrary !== null) {
    return arbitrary[1].toLowerCase();
  }
  const named = /^text-([a-z]+)-(\d+)$/.exec(name);
  const palette = named
    ? (colors as unknown as Record<string, Record<string, string>>)[named[1]]
    : undefined;
  const value = named ? palette?.[named[2]] : undefined;
  if (value === undefined) {
    throw new Error(`not a Tailwind text color: ${name}`);
  }
  return value.startsWith("#") ? value.toLowerCase() : oklchHex(value);
}

/** A tint's day and night colors, from its classes; a tint with no `dark:` class keeps its day one. */
function tintHex(tint: string): { light: string; dark: string } {
  const classes = tint.split(/\s+/);
  const light = classes.find((name) => name.startsWith("text-"));
  const dark = classes.find((name) => name.startsWith("dark:text-"));
  if (light === undefined) {
    throw new Error(`a tint with no text color: ${tint}`);
  }
  const lightHex = textClassHex(light);
  return {
    light: lightHex,
    dark: dark === undefined ? lightHex : textClassHex(dark.slice(5)),
  };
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
    // Every lens in every region under each switch set the apps offer, from the region's own factors.
    weightCases: weightCases(),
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
      // The chip's text color, day and night.
      tint: tintHex(factor.tint),
      overlay: factor.overlay,
      chip: !UNCHIPPED.has(factor.key),
    })),
    // The route cards' scaffolding chip wears its gate's face.
    sheds: (() => {
      const gate = GATES.find((entry) => entry.key === "allowSheds");
      if (gate === undefined) {
        throw new Error("no scaffolding gate");
      }
      return {
        icon: iconName(gate.icon),
        label: "Under scaffolding",
        tint: tintHex(gate.tint),
      };
    })(),
  };
}

/** The data credits the About screen lists: each region's sources, then the shared ones. */
export function creditsFixture(): unknown {
  return { regions: CITY_SOURCES, shared: SHARED_SOURCES };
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
    // The tile zoom (256 px tiles; MapLibre's zoom is one less) a region opens at.
    cityZoom: CITY_ZOOM,
    manifestVersion: manifest.version,
    cities: CITIES.map((city) => ({
      ...city,
      factors: cityFactors(city),
    })),
  };
}

/** Writes the tree data manifest the apps bundle, which names each region's tree files. */
async function exportTreeCoverManifest(): Promise<string> {
  const path = join(SHARED_DIR, "tree-cover-manifest.json");
  await writeFile(path, stableJson(manifest));
  return path;
}

if (import.meta.main) {
  const written = [
    await writeFixture("lenses.json", lensesFixture()),
    await writeFixture("factors.json", factorsFixture()),
    await writeFixture("overlays.json", overlaysFixture()),
    await writeFixture("cities.json", citiesFixture()),
    await writeFixture("url-state.json", exportUrlState()),
    await writeFixture("credits.json", creditsFixture()),
    await writeFixture("walks.json", exportWalks()),
    await exportTreeCoverManifest(),
    ...(await exportBasemap()),
  ];
  for (const path of written) {
    console.log(`wrote ${path}`);
  }
}
