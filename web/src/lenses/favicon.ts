import { nightColor } from "../overlays/line-colors";
import type { ThemeName } from "../theme/palette";

// static/icon.svg's leaf compass, inlined so the tab icon can be swapped to a data URI without a round trip.
const LEAF = "M0 0 C 9 -10, 9 -28, 0 -40 C -9 -28, -9 -10, 0 0 Z";
const BACKGROUND: Record<ThemeName, string> = {
  light: "#f3f1e7",
  dark: "#0d1a14",
};
const SIDE_LEAF: Record<ThemeName, string> = {
  light: "#9cc9a9",
  dark: "#2f6b52",
};
// Past what night lines get on the map, since the leaf is a few pixels wide in a tab.
const NIGHT_LEAF_CONTRAST = 4.5;

/** The tab icon's leaf compass with its north leaf in the given color, lifted to read on the dark tile. */
export function lensIconSvg(hex: string, theme: ThemeName): string {
  const northLeaf =
    theme === "light" ? hex : nightColor(hex, NIGHT_LEAF_CONTRAST);
  const sideLeaves = [90, 180, 270]
    .map(
      (angle) =>
        `<path fill="${SIDE_LEAF[theme]}" transform="rotate(${angle}) scale(0.66)" d="${LEAF}"/>`,
    )
    .join("");
  return `<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 100 100"><clipPath id="hole"><path clip-rule="evenodd" d="M0 0H100V100H0Z M54 56.8A4 4 0 1 0 46 56.8A4 4 0 1 0 54 56.8Z"/></clipPath><rect width="100" height="100" rx="22" fill="${BACKGROUND[theme]}"/><g clip-path="url(#hole)"><g transform="translate(50 56.8)">${sideLeaves}<path fill="${northLeaf}" d="${LEAF}"/></g></g></svg>`;
}

/** The tab icon for a lens, as a data URI. */
export function lensIconHref(hex: string, theme: ThemeName): string {
  return `data:image/svg+xml,${encodeURIComponent(lensIconSvg(hex, theme))}`;
}
