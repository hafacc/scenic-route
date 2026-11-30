import { expect, test } from "bun:test";
import { projectX, projectY, unproject } from "./mercator";

// Sub-pixel drift would seam overlays. These numbers were read from Leaflet's EPSG:3857 before it was
// removed; the overlays drawn since still line up with every tile cut against them.

const PROJECTED = [
  {
    lat: 40.7128,
    lng: -74.006,
    zoom: 0,
    x: 75.37351111111111,
    y: 96.25108435405022,
  },
  {
    lat: 40.7128,
    lng: -74.006,
    zoom: 13,
    x: 617459.8030222222,
    y: 788488.8830283794,
  },
  {
    lat: 40.758,
    lng: -73.9855,
    zoom: 16,
    x: 4940633.793422222,
    y: 6305131.090870054,
  },
  {
    lat: 37.7749,
    lng: -122.4194,
    zoom: 11,
    x: 83857.82670222226,
    y: 202648.28887196147,
  },
  {
    lat: 38.627,
    lng: -90.1994,
    zoom: 18,
    x: 16740045.145884447,
    y: 25736847.096199706,
  },
  {
    lat: -33.8688,
    lng: 151.2093,
    zoom: 7,
    x: 30147.406506666666,
    y: 19663.822895801175,
  },
  { lat: 85, lng: 179.9, zoom: 3, x: 2047.431111111111, y: 3.3544494818386283 },
  {
    lat: -89,
    lng: -180,
    zoom: 22,
    x: 2 ** -24,
    y: 1073741823.9997714,
  },
  { lat: 0, lng: 0, zoom: 5, x: 4096, y: 4096 },
  {
    lat: 51.5074,
    lng: -0.1278,
    zoom: 20,
    x: 134122433.41312,
    y: 89261640.2949618,
  },
];

// Whole-pixel tile corners, as `coords.{x,y} * TILE_SIZE` yields, not round-tripped values.
const CORNERS = [
  { x: 0, y: 0, zoom: 0, lat: 85.0511287798066, lng: -180 },
  { x: 256, y: 256, zoom: 0, lat: -85.0511287798066, lng: 180 },
  {
    x: 1234688,
    y: 1576960,
    zoom: 14,
    lat: 40.713955826286046,
    lng: -74.02587890625001,
  },
  {
    x: 308736,
    y: 393984,
    zoom: 12,
    lat: 40.78054143186031,
    lng: -74.00390625000001,
  },
  {
    x: 19755008,
    y: 25230592,
    zoom: 18,
    lat: 40.71707851579789,
    lng: -74.02587890625001,
  },
  { x: 536870912, y: 536870912, zoom: 22, lat: 0, lng: 0 },
  {
    x: 76800,
    y: 179200,
    zoom: 10,
    lat: -54.97761367069625,
    lng: -74.53125000000001,
  },
];

test("projects exactly as leaflet's EPSG:3857 did", () => {
  for (const { lat, lng, zoom, x, y } of PROJECTED) {
    expect(projectX(lng, zoom)).toBe(x);
    expect(projectY(lat, zoom)).toBe(y);
  }
});

test("unprojects tile corners exactly as leaflet's EPSG:3857 did", () => {
  for (const { x, y, zoom, lat, lng } of CORNERS) {
    const actual = unproject(x, y, zoom);
    expect(actual.lat).toBe(lat);
    expect(actual.lng).toBe(lng);
  }
});
