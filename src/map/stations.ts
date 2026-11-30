import type { Feature, FeatureCollection, Point } from "geojson";
import type { ExpressionSpecification, LayerSpecification } from "maplibre-gl";
import { fetchData } from "../data/url";
import { STATION_LABEL_COLOR } from "../overlays/colors";
import { letterColor, lineColor } from "../overlays/line-colors";
import {
  decodeSubway,
  mergeStations,
  type Subway,
  type SubwayRoute,
  type SubwayStation,
  stationRouteIndices,
} from "../subway/format";
import type { ThemeName } from "../theme/palette";
import {
  NAME_GAP_PX,
  nameEms,
  nameLayout,
  namePaint,
  shownName,
} from "./names";
import { glZoom } from "./zoom";

// Subway stations: a ringed white disc, then from BULLET_ZOOM a block of its routes' bullets, and a name.

/** The stations' GeoJSON source. */
export const STATION_SOURCE = "subway-stations";

/** The station layers, bottom to top within their groups; the subway layer shows them all. */
export const STATION_LAYERS = {
  dots: "subway-stations",
  bullets: "subway-bullets",
  names: "subway-names",
  // An invisible copy of the bullets above every name, so no name is set over a bullet block.
  room: "subway-bullet-room",
} as const;

// The MTA map's ringed white disc; below z13 discs smear together (91 within 6 px at z12).
const STATION_MIN_ZOOM = 13;
const STATION_BASE_RADIUS_PX = 2.5;
const STATION_GROWTH_PX = 0.4; // per zoom
const STATION_OUTLINE_PX = 1.5; // the disc's ring; a bullet's 1 px outline is thinner
const STATION_FILL = "#ffffff";
// Rings a station whose routes differ in color, and fills a bullet whose route the file doesn't name.
const NEUTRAL_COLOR = "#334155"; // slate-700
const NAME_MIN_ZOOM = 15;

// The first zoom where under 5% of bullet blocks overlap another (1.7% NYC, 4.1% SF).
const BULLET_ZOOM = 15;
// Wraps so the block stays about square; Times Sq (10 routes) and Powell (12) take three rows.
const BULLETS_PER_ROW = 4;
const BULLET_GAP_PX = 1.5;
const BULLET_OUTLINE = "#ffffff"; // parts touching bullets, and lifts a dark one off a dark map
const BULLET_OUTLINE_PX = 1;
// Grows 2 px a zoom from BULLET_ZOOM; the smallest a two-letter name reads in, which SF's cable cars need.
const BULLET_BASE_DIAMETER_PX = 12;
const BULLET_MAX_DIAMETER_PX = 16;
const BULLET_FULL_ZOOM =
  BULLET_ZOOM + (BULLET_MAX_DIAMETER_PX - BULLET_BASE_DIAMETER_PX) / 2;
// The MTA's own bullet proportions; a two-character name is set smaller and squeezed to fit.
const BULLET_TEXT_WIDTH = 0.82;
const BULLET_TEXT_SIZE = 0.78;
const BULLET_PAIR_TEXT_SIZE = 0.6;
// A diamond is a narrower box than a circle of the same width, so its name gets less room.
const DIAMOND_TEXT_WIDTH = 0.58;
// Longer names are words, so the color carries the route: BART's are named "Yellow", "Red" and so on.
const BULLET_MAX_TEXT_CHARS = 2;
const BULLET_FONT_FAMILY = "system-ui, sans-serif";
const BULLET_REFERENCE_PX = 10;

/** One route's bullet: its fill, its letter color by day, its name, and whether it is an express. */
interface RouteBullet {
  color: string;
  textColor: string;
  text: string;
  diamond: boolean;
}

/** One station marker: merged records, with the routes calling there in feed order. */
interface StationMarker {
  lng: number;
  lat: number;
  name: string;
  routes: number[]; // indices into the feed's routes, express pairs folded
  ring: string; // the disc's ring before the theme's lift
}

/** Every station marker of a feed and the bullet of each of its routes. */
export interface Stations {
  bullets: RouteBullet[];
  markers: StationMarker[];
}

// The MTA signs express routes (6X, FX, 7X) as a diamond around the plain name, never as "6X".
// Every express stop is also a local stop (checked in the feed), so the diamond alone says both.
function foldExpressPairs(
  indices: readonly number[],
  routes: readonly SubwayRoute[],
): number[] {
  const expressed = new Set(
    indices
      .map((index) => routes[index]?.shortName)
      .filter((name): name is string => name?.endsWith("X") ?? false)
      .map((name) => name.slice(0, -1)),
  );
  return indices.filter((index) => {
    const name = routes[index]?.shortName;
    return name === undefined || !expressed.has(name);
  });
}

function routeBullets(routes: readonly SubwayRoute[]): RouteBullet[] {
  const names = new Set(routes.map(({ shortName }) => shortName));
  return routes.map(({ color, textColor, shortName }) => {
    const diamond =
      shortName.endsWith("X") && names.has(shortName.slice(0, -1));
    return {
      color,
      textColor,
      text: diamond ? shortName.slice(0, -1) : shortName,
      diamond,
    };
  });
}

// A station on two trunks is neither's color, so only a single shared color (4/5/6 green) is used.
function stationRing(
  station: SubwayStation,
  routes: readonly SubwayRoute[],
): string {
  const colors = new Set(
    routes
      .filter((_, index) => (station.routes & (1 << index)) !== 0)
      .map(({ color }) => color),
  );
  return colors.size === 1 ? [...colors][0] : NEUTRAL_COLOR;
}

/** A feed's station markers: one per place, NYC's complexes and SF's per-curb stops merged. */
export function stationMarkers({ routes, stations }: Subway): Stations {
  return {
    bullets: routeBullets(routes),
    markers: mergeStations(stations).map((station) => ({
      lng: station.lng,
      lat: station.lat,
      name: station.name,
      routes: foldExpressPairs(stationRouteIndices(station), routes),
      ring: stationRing(station, routes),
    })),
  };
}

const loaded = new Map<string, Promise<Stations>>();

/** Fetch a subway blob and read its station markers, once per URL while it keeps succeeding. */
export function loadStations(url: string): Promise<Stations> {
  const pending = loaded.get(url);
  if (pending) {
    return pending;
  } else {
    const request = fetchData(url)
      .then(async (response) => {
        if (!response.ok) {
          throw new Error(`${url}: ${response.status} ${response.statusText}`);
        }
        return stationMarkers(decodeSubway(await response.arrayBuffer()));
      })
      .catch((error: unknown) => {
        loaded.delete(url);
        throw error;
      });
    loaded.set(url, request);
    return request;
  }
}

/** A block of bullets' size at the largest bullet, in px: rows wrap at BULLETS_PER_ROW. */
interface BulletBlock {
  pitch: number; // one bullet's center to the next
  rows: number;
  halfWidth: number;
  halfHeight: number;
}

/** The block `count` bullets make at the largest bullet. */
function bulletBlock(count: number): BulletBlock {
  const pitch = BULLET_MAX_DIAMETER_PX + BULLET_GAP_PX;
  const rows = Math.ceil(count / BULLETS_PER_ROW);
  return {
    pitch,
    rows,
    halfWidth: (Math.min(count, BULLETS_PER_ROW) * pitch - BULLET_GAP_PX) / 2,
    halfHeight: (rows * pitch - BULLET_GAP_PX) / 2,
  };
}

/** The image id of a block of bullets, one per city and set of routes. */
export function bulletImageId(city: string, routes: readonly number[]): string {
  return `bullets-${city}-${routes.join("-")}`;
}

// Width scales with font size, so one measurement per name serves every bullet size.
const referenceWidths = new Map<string, number>();

function bulletText(
  context: OffscreenCanvasRenderingContext2D,
  { text, diamond }: RouteBullet,
  diameter: number,
): { size: number; squeeze: number } | null {
  if (!text || text.length > BULLET_MAX_TEXT_CHARS) {
    return null;
  }
  let reference = referenceWidths.get(text);
  if (reference === undefined) {
    context.font = `700 ${BULLET_REFERENCE_PX}px ${BULLET_FONT_FAMILY}`;
    reference = context.measureText(text).width;
    referenceWidths.set(text, reference);
  }
  const size =
    diameter * (text.length > 1 ? BULLET_PAIR_TEXT_SIZE : BULLET_TEXT_SIZE);
  const room = diameter * (diamond ? DIAMOND_TEXT_WIDTH : BULLET_TEXT_WIDTH);
  const width = (reference * size) / BULLET_REFERENCE_PX;
  return { size, squeeze: Math.min(1, room / width) };
}

function bulletPath(
  context: OffscreenCanvasRenderingContext2D,
  centerX: number,
  centerY: number,
  radius: number,
  diamond: boolean,
): void {
  context.beginPath();
  if (diamond) {
    context.moveTo(centerX, centerY - radius);
    context.lineTo(centerX + radius, centerY);
    context.lineTo(centerX, centerY + radius);
    context.lineTo(centerX - radius, centerY);
    context.closePath();
  } else {
    context.arc(centerX, centerY, radius, 0, 2 * Math.PI);
  }
}

/** The px an image of a block needs on each side: half the block plus its outline's reach. */
function bulletImageHalfSize(count: number): {
  halfWidth: number;
  halfHeight: number;
} {
  const { halfWidth, halfHeight } = bulletBlock(count);
  return {
    halfWidth: halfWidth + BULLET_OUTLINE_PX,
    halfHeight: halfHeight + BULLET_OUTLINE_PX,
  };
}

/**
 * Draw a station's block of bullets at the largest bullet, centered on (centerX, centerY).
 *
 * route_text_color names the bullet by day; at night letterColor sets it off the lifted fill.
 */
export function drawBullets(
  context: OffscreenCanvasRenderingContext2D,
  bullets: readonly RouteBullet[],
  routes: readonly number[],
  centerX: number,
  centerY: number,
  theme: ThemeName,
): void {
  const diameter = BULLET_MAX_DIAMETER_PX;
  const { pitch, rows, halfHeight } = bulletBlock(routes.length);
  const radius = diameter / 2;
  context.lineWidth = BULLET_OUTLINE_PX;
  context.strokeStyle = BULLET_OUTLINE;
  context.textAlign = "center";
  context.textBaseline = "middle";
  for (let row = 0; row < rows; row++) {
    const inRow = routes.slice(
      row * BULLETS_PER_ROW,
      (row + 1) * BULLETS_PER_ROW,
    );
    // Each row is centered on its own, so a short last row sits under the middle.
    const left = centerX - (inRow.length * pitch - BULLET_GAP_PX) / 2 + radius;
    const rowY = centerY - halfHeight + radius + row * pitch;
    for (const [column, index] of inRow.entries()) {
      const bullet = bullets[index];
      const bulletX = left + column * pitch;
      context.fillStyle = lineColor(bullet?.color ?? NEUTRAL_COLOR, theme);
      bulletPath(context, bulletX, rowY, radius, bullet?.diamond ?? false);
      context.fill();
      context.stroke();
      const legend = bullet && bulletText(context, bullet, diameter);
      if (bullet && legend) {
        context.font = `700 ${legend.size}px ${BULLET_FONT_FAMILY}`;
        context.fillStyle = letterColor(bullet.color, bullet.textColor, theme);
        context.save();
        context.translate(bulletX, rowY);
        context.scale(legend.squeeze, 1);
        context.fillText(bullet.text, 0, 0);
        context.restore();
      }
    }
  }
}

/** Each block of bullets a city's stations show, keyed by image id, drawn for `theme` at `ratio`. */
export function bulletImages(
  city: string,
  { bullets, markers }: Stations,
  theme: ThemeName,
  ratio: number,
): Map<string, ImageData> {
  const images = new Map<string, ImageData>();
  for (const { routes } of markers) {
    const id = bulletImageId(city, routes);
    if (images.has(id) || routes.length === 0) {
      continue;
    }
    const { halfWidth, halfHeight } = bulletImageHalfSize(routes.length);
    const width = Math.ceil(2 * halfWidth * ratio);
    const height = Math.ceil(2 * halfHeight * ratio);
    const canvas = new OffscreenCanvas(width, height);
    const context = canvas.getContext("2d");
    if (!context) {
      throw new Error("no 2d context for a bullet image");
    }
    context.scale(ratio, ratio);
    drawBullets(
      context,
      bullets,
      routes,
      width / ratio / 2,
      height / ratio / 2,
      theme,
    );
    images.set(id, context.getImageData(0, 0, width, height));
  }
  return images;
}

/** The properties a station feature carries. */
interface StationProperties {
  name: string;
  rank: number; // busiest first: names are offered a place in this order
  bullets: string; // the image of its block of bullets, "" for a station no route calls at
  "ring-light": string;
  "ring-dark": string;
  // The name's offset from the station, in ems, with the smallest and the largest bullets.
  "offset-small": [number, number];
  "offset-large": [number, number];
}

// The ratio of the smallest bullet to the largest, the drawn image's size.
const SMALL_SCALE = BULLET_BASE_DIAMETER_PX / BULLET_MAX_DIAMETER_PX;

function nameOffset(count: number, scale: number): [number, number] {
  const { halfWidth, halfHeight } = bulletBlock(count);
  return [
    nameEms(halfWidth * scale + NAME_GAP_PX),
    nameEms(halfHeight * scale),
  ];
}

/** The stations' source data for one city. */
export function stationFeatures(
  city: string,
  { markers }: Stations,
): FeatureCollection<Point, StationProperties> {
  // Stable, so equally busy stations keep the file's order.
  const busiestFirst = markers
    .map((_, index) => index)
    .sort(
      (left, right) =>
        markers[right].routes.length - markers[left].routes.length,
    );
  const ranks = new Array<number>(markers.length);
  for (const [rank, index] of busiestFirst.entries()) {
    ranks[index] = rank;
  }
  const features: Feature<Point, StationProperties>[] = markers.map(
    (marker, index) => ({
      type: "Feature",
      geometry: { type: "Point", coordinates: [marker.lng, marker.lat] },
      properties: {
        name: shownName(marker.name),
        rank: ranks[index],
        bullets: marker.routes.length ? bulletImageId(city, marker.routes) : "",
        "ring-light": lineColor(marker.ring, "light"),
        "ring-dark": lineColor(marker.ring, "dark"),
        "offset-small": nameOffset(marker.routes.length, SMALL_SCALE),
        "offset-large": nameOffset(marker.routes.length, 1),
      },
    }),
  );
  return { type: "FeatureCollection", features };
}

// From the smallest bullet at BULLET_ZOOM to the drawn size, linear like the old 2 px a zoom.
function byBulletSize(
  small: unknown,
  large: unknown,
  zoomShift = 0,
): ExpressionSpecification {
  return [
    "interpolate",
    ["linear"],
    ["zoom"],
    glZoom(BULLET_ZOOM) + zoomShift,
    small,
    glZoom(BULLET_FULL_ZOOM) + zoomShift,
    large,
  ] as ExpressionSpecification;
}

function bulletLayout(): Record<string, unknown> {
  return {
    visibility: "none",
    "icon-image": ["get", "bullets"],
    "icon-size": byBulletSize(SMALL_SCALE, 1),
    "icon-allow-overlap": true,
    "icon-padding": 0,
  };
}

/** The station discs and bullets, which sit with the subway lines under the route. */
export function stationMarkerLayers(theme: ThemeName): LayerSpecification[] {
  return [
    {
      id: STATION_LAYERS.dots,
      type: "circle",
      source: STATION_SOURCE,
      minzoom: glZoom(STATION_MIN_ZOOM),
      maxzoom: glZoom(BULLET_ZOOM),
      layout: { visibility: "none" },
      paint: {
        "circle-color": STATION_FILL,
        // The old ring straddled the disc's edge; MapLibre strokes outside the radius.
        "circle-radius": [
          "interpolate",
          ["linear"],
          ["zoom"],
          glZoom(STATION_MIN_ZOOM),
          STATION_BASE_RADIUS_PX - STATION_OUTLINE_PX / 2,
          glZoom(BULLET_ZOOM),
          STATION_BASE_RADIUS_PX +
            (BULLET_ZOOM - STATION_MIN_ZOOM) * STATION_GROWTH_PX -
            STATION_OUTLINE_PX / 2,
        ],
        "circle-stroke-width": STATION_OUTLINE_PX,
        "circle-stroke-color": ["get", `ring-${theme}`],
      },
    },
    {
      id: STATION_LAYERS.bullets,
      type: "symbol",
      source: STATION_SOURCE,
      minzoom: glZoom(BULLET_ZOOM),
      layout: { ...bulletLayout(), "icon-ignore-placement": true },
    },
  ] as LayerSpecification[];
}

/** The station names and the room kept around every bullet block, which sit above the basemap's names. */
export function stationNameLayers(theme: ThemeName): LayerSpecification[] {
  return [
    {
      id: STATION_LAYERS.names,
      type: "symbol",
      source: STATION_SOURCE,
      minzoom: glZoom(NAME_MIN_ZOOM),
      layout: {
        visibility: "none",
        // MapLibre sizes an icon's collision box one zoom deeper than the tile it lays out, and a
        // name's offset at the tile's own zoom, so the name steps out to the box it must clear.
        ...nameLayout(
          "below",
          byBulletSize(["get", "offset-small"], ["get", "offset-large"], -1),
        ),
        "symbol-sort-key": ["get", "rank"],
      },
      paint: namePaint(STATION_LABEL_COLOR[theme], theme),
    },
    {
      id: STATION_LAYERS.room,
      type: "symbol",
      source: STATION_SOURCE,
      minzoom: glZoom(BULLET_ZOOM),
      layout: bulletLayout(),
      paint: { "icon-opacity": 0 },
    },
  ] as LayerSpecification[];
}
