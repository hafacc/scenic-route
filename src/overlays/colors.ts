import type { ThemeName } from "../theme/palette";

// One color per layer in every lens; night halves lift for contrast, day halves hold 3:1 on white.

// Ochre, apart from the sun slider's amber.
export const LANDMARK_COLOR: Record<ThemeName, string> = {
  light: "#bd8c1d",
  dark: "#d7b16d",
};

// Label text; the light ochre is under 4.5:1 on the basemap's off-white.
export const LANDMARK_TEXT_COLOR: Record<ThemeName, string> = {
  light: "#8e6704",
  dark: LANDMARK_COLOR.dark,
};

// Dusty rose, shared by Historic and Street life.
export const LEGACY_COLOR: Record<ThemeName, string> = {
  light: "#c46e83",
  dark: "#e5a2b0",
};

// Label text; the light rose is under 4.5:1 on the basemap's off-white.
export const LEGACY_TEXT_COLOR: Record<ThemeName, string> = {
  light: "#a14a60",
  dark: LEGACY_COLOR.dark,
};

// Ultramarine ink, the one cool dot beside Historic's warm layers.
export const ART_COLOR: Record<ThemeName, string> = {
  light: "#2552aa",
  dark: "#92b8fd",
};

// Also the route layer's ferry-leg color.
export const FERRY_COLOR: Record<ThemeName, string> = {
  light: "#2563eb", // blue-600
  dark: "#60a5fa", // blue-400
};

export const HIGHWAY_COLOR: Record<ThemeName, string> = {
  light: "#ef4444", // red-500
  dark: "#f87171", // red-400
};

// Binary, no intensity grading; dusk violet, Street life's family.
export const COMMERCIAL_COLOR: Record<ThemeName, string> = {
  light: "#8e3eae",
  dark: "#c28bdb",
};

// Brick, Historic's accent; warm against commercial's violet after compositing.
export const HISTORIC_COLOR: Record<ThemeName, string> = {
  light: "#9c3a11",
  dark: "#d98f75",
};

// Muted at night so the full-strength key swatch doesn't shout beside the other washes.
export const INDUSTRIAL_COLOR: Record<ThemeName, string> = {
  light: "#db2777", // pink-600
  dark: "#e085b3",
};

// Sage, a grayer green than the canopy ramp's teal, which paints a different measure of the trees.
export const TREE_COVER_COLOR: Record<ThemeName, string> = {
  light: "#56705c",
  dark: "#a9c7b0",
};

// Indigo, which no other layer wears; the dark stop is a step lighter so a faint street still reads.
export const WALK_COLOR: Record<ThemeName, string> = {
  light: "#4f46e5", // indigo-600
  dark: "#818cf8", // indigo-400
};

export const SHED_COLOR: Record<ThemeName, string> = {
  light: "#ea580c", // orange-600
  dark: "#fb923c", // orange-400
};

/** The subway overlay's legend color: the feed's A/C/E blue; routes draw in the agency's colors (src/map/subway-lines.ts). */
export const SUBWAY_COLOR: Record<ThemeName, string> = {
  light: "#0062cf",
  dark: "#4d94ff",
};

// Station names over the basemap-colored label halo: ink by day, white by night.
export const STATION_LABEL_COLOR: Record<ThemeName, string> = {
  light: "#334155", // slate-700
  dark: "#ffffff",
};

// The app's destination green, since the directions control turns a found place into a destination.
export const SEARCH_PIN_COLOR: Record<ThemeName, string> = {
  light: "#34d399", // emerald-400
  dark: "#6ee7b7", // emerald-300
};
