import { expect, test } from "bun:test";
import { FLAVORS } from "../basemap/flavor";
import { STATION_LABEL_COLOR } from "../overlays/colors";
import { contrast } from "../overlays/line-colors";
import { nameHalo, shownName } from "./names";
import { POINT_OVERLAYS } from "./points";

// Red, green and blue of `rgba(r, g, b, a)`.
function channels(color: string): number[] {
  return color
    .slice(color.indexOf("(") + 1)
    .split(",")
    .slice(0, 3)
    .map(Number);
}

function hex(color: string): string {
  return `#${channels(color)
    .map((channel) => channel.toString(16).padStart(2, "0"))
    .join("")}`;
}

test("the halo is the theme's basemap background", () => {
  for (const theme of ["light", "dark"] as const) {
    expect(hex(nameHalo(theme))).toBe(FLAVORS[theme].background as string);
  }
});

test("every name fill reaches 4.5:1 on its theme's halo", () => {
  const fills = {
    ...Object.fromEntries(
      POINT_OVERLAYS.map(({ id, labelColor }) => [id, labelColor]),
    ),
    station: STATION_LABEL_COLOR,
  };
  for (const theme of ["light", "dark"] as const) {
    for (const [layer, fill] of Object.entries(fills)) {
      const ratio = contrast(fill[theme], hex(nameHalo(theme)));
      expect({ layer, theme, pass: ratio >= 4.5 }).toEqual({
        layer,
        theme,
        pass: true,
      });
    }
  }
});

test("a long name is cut to one bounded line", () => {
  expect(shownName("Bethesda Fountain")).toBe("Bethesda Fountain");
  const long = shownName("The Metropolitan Museum of Art Fifth Avenue");
  expect(long.length).toBe(26);
  expect(long.endsWith("…")).toBe(true);
});
