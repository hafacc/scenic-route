// Ids 0..10 are the top genera by rank, 11 is "Other"; categorical, so one palette for both themes.
import { hexToRgb, type Rgb } from "../theme/palette";

export const OTHER_GENUS_ID = 11;

// Vivid enough to read through the basemap; neighbors in hue alternate dark and light, so they stay apart under deuteranopia.
export const GENUS_HEX: readonly string[] = [
  "#d42a45", // crimson, dark
  "#f99d38", // orange, light
  "#f4cf1f", // yellow, lightest
  "#779c12", // leaf green, mid
  "#0f8a5c", // deep green, dark
  "#52e0cf", // aqua, light
  "#1580c2", // blue, dark
  "#8fb6ff", // sky, light
  "#a56ee8", // violet, mid
  "#8e2a94", // plum, darkest
  "#ff86b7", // pink, light
  "#8ea889", // Other: a quiet sage, also the hue of canopy no inventory names
];

export const GENUS_COLORS: readonly Rgb[] = GENUS_HEX.map(hexToRgb);

export const GENUS_COUNT = GENUS_COLORS.length;

// A stray id falls to "Other" rather than throwing or borrowing another genus's hue.
export function genusColor(id: number): Rgb {
  if (id < 0 || id >= OTHER_GENUS_ID || !Number.isInteger(id)) {
    return GENUS_COLORS[OTHER_GENUS_ID];
  }
  return GENUS_COLORS[id];
}

export function genusCss(id: number, alpha = 1): string {
  const { red, green, blue } = genusColor(id);
  const bounded = Math.min(1, Math.max(0, alpha));
  return `rgba(${Math.round(red)}, ${Math.round(green)}, ${Math.round(blue)}, ${bounded.toFixed(3)})`;
}
