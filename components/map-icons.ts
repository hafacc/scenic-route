import { SEARCH_PIN_COLOR } from "../src/overlays/colors";
import { hexToRgb, type ThemeName } from "../src/theme/palette";

/** A marker's look: its markup, size and the point that sits on the map, in px from its top left. */
export interface MarkerIcon {
  className: string;
  html: string;
  size: [number, number];
  anchor: [number, number];
  // Where a tooltip's tip points, from the anchor.
  tooltipAnchor?: [number, number];
}

// The gradient id must differ per pin, since both SVGs share one document.
function teardropSvg(gradientId: string, from: string, to: string): string {
  return `
<svg xmlns="http://www.w3.org/2000/svg" width="30" height="40" viewBox="0 0 30 40">
  <defs>
    <linearGradient id="${gradientId}" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="${from}"/>
      <stop offset="100%" stop-color="${to}"/>
    </linearGradient>
  </defs>
  <path d="M15 1C7.82 1 2 6.82 2 14c0 9.5 13 24 13 24s13-14.5 13-24C28 6.82 22.18 1 15 1z"
        fill="url(#${gradientId})" stroke="#ffffff" stroke-width="2"/>
  <circle cx="15" cy="14" r="4.5" fill="#ffffff"/>
</svg>`.trim();
}

/** The saved pin's green teardrop. */
export const savedIcon: MarkerIcon = {
  className: "scenic-saved-pin",
  html: teardropSvg("scenicPinGrad", "#34d399", "#059669"),
  size: [30, 40],
  anchor: [15, 39],
  tooltipAnchor: [0, -34],
};

// Darkened by lightness at fixed saturation; mixing toward black drains the color to gray.
function shaded(hex: string, scale: number): string {
  const { red, green, blue } = hexToRgb(hex);
  const channels = [red, green, blue].map((channel) => channel / 255);
  const lightness = (Math.max(...channels) + Math.min(...channels)) / 2;
  const darker = lightness * scale;
  // Rescaling to the room the darker midpoint leaves is what holds saturation.
  const room =
    (1 - Math.abs(2 * darker - 1)) / (1 - Math.abs(2 * lightness - 1));
  const hexOf = (channel: number): string =>
    Math.round(
      Math.min(1, Math.max(0, darker + (channel - lightness) * room)) * 255,
    )
      .toString(16)
      .padStart(2, "0");
  return `#${channels.map(hexOf).join("")}`;
}

/** The search pin, built per theme since the green is a light/dark pair. */
export function searchIcon(
  theme: ThemeName,
  accent?: string | null,
): MarkerIcon {
  const green = accent ?? SEARCH_PIN_COLOR[theme];
  return {
    className: "scenic-search-pin",
    html: teardropSvg(
      `scenicSearchPinGrad-${green.slice(1)}`,
      green,
      shaded(green, 0.8),
    ),
    size: [30, 40],
    anchor: [15, 39],
  };
}

/** The route destination: the saved pin, or a teardrop in the lens's accent. */
export function destIcon(accent: string | null): MarkerIcon {
  if (accent === null) {
    return savedIcon;
  } else {
    return {
      ...savedIcon,
      html: teardropSvg(
        `scenicDestGrad-${accent.slice(1)}`,
        accent,
        shaded(accent, 0.8),
      ),
    };
  }
}

const DOT_SIZE: [number, number] = [28, 28];
const DOT_ANCHOR: [number, number] = [14, 14];

/** The route start: a static dot, without the live location's pulse ring. */
export const startIcon: MarkerIcon = {
  className: "",
  html: '<div class="scenic-draft-pin"><div class="scenic-draft-pin-dot"></div></div>',
  size: DOT_SIZE,
  anchor: DOT_ANCHOR,
};

/** A pin being placed: the start dot with a pulse ring. */
export const draftIcon: MarkerIcon = {
  className: "",
  html: '<div class="scenic-draft-pin"><div class="scenic-draft-pin-ring"></div><div class="scenic-draft-pin-dot"></div></div>',
  size: DOT_SIZE,
  anchor: DOT_ANCHOR,
};

/** The live location. */
export const userIcon: MarkerIcon = {
  className: "",
  html: '<div class="scenic-user-pin"><div class="scenic-user-pin-ring"></div><div class="scenic-user-pin-dot"></div></div>',
  size: DOT_SIZE,
  anchor: DOT_ANCHOR,
};
