import type { ExpressionSpecification } from "maplibre-gl";
import { FLAVORS } from "../basemap/flavor";
import type { ThemeName } from "../theme/palette";

// How every overlay's names are set: one size and font, a halo cut out of the map, one line each.

/** The font overlay names are set in, one of the stacks shipped in static/fonts/. */
const NAME_FONT = "Noto Sans Medium";

/** Overlay name size, in px. */
const NAME_SIZE = 11;

/** Between a marker's edge and the start of its name, in px. */
export const NAME_GAP_PX = 3;

// Long names truncate with an ellipsis so a name stays one bounded line.
const NAME_MAX_CHARS = 26;
// Half the old 3 px canvas stroke, which reached that far past the glyphs.
const HALO_WIDTH_PX = 1.5;
// Near-opaque, so names look cut out of the map.
const HALO_ALPHA = 0.88;

/** The basemap's own background, so the halo reads as a gap in the map rather than a shadow. */
export function nameHalo(theme: ThemeName): string {
  const hex = FLAVORS[theme].background as string;
  const [red, green, blue] = [1, 3, 5].map((at) =>
    Number.parseInt(hex.slice(at, at + 2), 16),
  );
  return `rgba(${red}, ${green}, ${blue}, ${HALO_ALPHA})`;
}

/** A name as drawn: truncated with an ellipsis past the longest a name may run. */
export function shownName(name: string): string {
  return name.length > NAME_MAX_CHARS
    ? `${name.slice(0, NAME_MAX_CHARS - 1)}…`
    : name;
}

/** Ems for a length in px, at the name size. */
export function nameEms(px: number): number {
  return px / NAME_SIZE;
}

/**
 * The layout of a name beside its marker, right of it or else left of it.
 *
 * `side` puts the name above or below the marker; `offset` is the marker's half size plus the gap,
 * in ems, as MapLibre applies it to whichever side wins.
 */
export function nameLayout(
  side: "above" | "below",
  offset: ExpressionSpecification,
): Record<string, unknown> {
  const vertical = side === "above" ? "bottom" : "top";
  return {
    "text-field": ["get", "name"],
    "text-font": [NAME_FONT],
    "text-size": NAME_SIZE,
    "text-variable-anchor": [`${vertical}-left`, `${vertical}-right`],
    "text-offset": offset,
    "text-justify": "auto",
    // Never wrapped: a name is one line, already cut to length.
    "text-max-width": 100,
    "text-padding": 0,
  };
}

/** The paint of a name in `color` over its halo. */
export function namePaint(
  color: string,
  theme: ThemeName,
): Record<string, unknown> {
  return {
    "text-color": color,
    "text-halo-color": nameHalo(theme),
    "text-halo-width": HALO_WIDTH_PX,
  };
}
