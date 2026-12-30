// static/icon.svg's leaf compass, inlined so the tab icon can be swapped to a data URI without a round trip.
const LEAF = "M0 0 C 9 -10, 9 -28, 0 -40 C -9 -28, -9 -10, 0 0 Z";
const BACKGROUND = "#f3f1e7";
const SIDE_LEAF = "#9cc9a9";

/** The tab icon's leaf compass with its north leaf in the given color. */
export function lensIconSvg(hex: string): string {
  const sideLeaves = [90, 180, 270]
    .map(
      (angle) =>
        `<path fill="${SIDE_LEAF}" transform="rotate(${angle}) scale(0.66)" d="${LEAF}"/>`,
    )
    .join("");
  return `<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 100 100"><clipPath id="hole"><path clip-rule="evenodd" d="M0 0H100V100H0Z M54 52A4 4 0 1 0 46 52A4 4 0 1 0 54 52Z"/></clipPath><rect width="100" height="100" rx="22" fill="${BACKGROUND}"/><g clip-path="url(#hole)"><g transform="translate(50 52)">${sideLeaves}<path fill="${hex}" d="${LEAF}"/></g></g></svg>`;
}

/** The tab icon for a lens, as a data URI. */
export function lensIconHref(hex: string): string {
  return `data:image/svg+xml,${encodeURIComponent(lensIconSvg(hex))}`;
}
