import { expect, test } from "bun:test";
import { FERRY_COLOR } from "../overlays/colors";
import {
  decodeFerries,
  decodeHighways,
  ferryFeatures,
  highwayFeatures,
  LINE_LAYERS,
  levelOpacity,
} from "./lines";

const ORIGIN_LNG = -74.1;
const ORIGIN_LAT = 40.6;
const SCALE = 1e-6;

function writeVarint(bytes: number[], value: number): void {
  let zigzag = (value << 1) ^ (value >> 31);
  do {
    const byte = zigzag & 0x7f;
    zigzag >>>= 7;
    bytes.push(zigzag === 0 ? byte : byte | 0x80);
  } while (zigzag !== 0);
}

interface Crossing {
  route: string;
  points: readonly { lng: number; lat: number }[];
}

// Enough of scripts/README.md's FERR layout to draw.
function encodeFerr(crossings: readonly Crossing[]): ArrayBuffer {
  const HEADER_BYTES = 56;
  const encoder = new TextEncoder();
  const names: string[] = [];
  const nameId = (name: string) => {
    const seen = names.indexOf(name);
    return seen < 0 ? names.push(name) - 1 : seen;
  };
  const quantize = (value: number, origin: number) =>
    Math.round((value - origin) / SCALE);

  const stops: { x: number; y: number; name: number }[] = [];
  const segments: {
    a: number;
    b: number;
    offset: number;
    count: number;
    route: number;
  }[] = [];
  const geometry: number[] = [];
  for (const { route, points } of crossings) {
    const ends = [points[0], points[points.length - 1]].map((point, index) => {
      stops.push({
        x: quantize(point.lng, ORIGIN_LNG),
        y: quantize(point.lat, ORIGIN_LAT),
        name: nameId(`${route} end ${index}`),
      });
      return stops.length - 1;
    });
    const offset = geometry.length;
    let previousX = 0;
    let previousY = 0;
    for (const { lng, lat } of points) {
      const x = quantize(lng, ORIGIN_LNG);
      const y = quantize(lat, ORIGIN_LAT);
      writeVarint(geometry, x - previousX);
      writeVarint(geometry, y - previousY);
      previousX = x;
      previousY = y;
    }
    segments.push({
      a: ends[0],
      b: ends[1],
      offset,
      count: points.length,
      route: nameId(route),
    });
  }

  const stopTable = HEADER_BYTES;
  const segmentTable = stopTable + stops.length * 12;
  const geometryOffset = segmentTable + segments.length * 20;
  const nameOffset = geometryOffset + Math.ceil(geometry.length / 4) * 4;
  const encoded = names.map((name) => encoder.encode(name));
  const nameBytes = encoded.reduce((total, name) => total + 2 + name.length, 4);

  const buffer = new ArrayBuffer(nameOffset + nameBytes);
  const bytes = new Uint8Array(buffer);
  const view = new DataView(buffer);
  bytes.set(encoder.encode("FERR"));
  view.setUint16(4, 2, true);
  view.setUint16(6, HEADER_BYTES, true);
  view.setUint32(8, stops.length, true);
  view.setUint32(12, segments.length, true);
  view.setFloat64(16, ORIGIN_LNG, true);
  view.setFloat64(24, ORIGIN_LAT, true);
  view.setFloat64(32, SCALE, true);
  view.setUint32(40, geometryOffset, true);
  view.setUint32(44, geometry.length, true);
  view.setUint32(48, nameOffset, true);
  view.setUint32(52, nameBytes, true);
  stops.forEach(({ x, y, name }, index) => {
    const record = stopTable + index * 12;
    view.setInt32(record, x, true);
    view.setInt32(record + 4, y, true);
    view.setUint32(record + 8, name, true);
  });
  segments.forEach(({ a, b, offset, count, route }, index) => {
    const record = segmentTable + index * 20;
    view.setUint32(record, a, true);
    view.setUint32(record + 4, b, true);
    view.setFloat32(record + 8, 600, true);
    view.setUint32(record + 12, offset, true);
    view.setUint16(record + 16, count, true);
    view.setUint16(record + 18, route, true);
  });
  bytes.set(geometry, geometryOffset);
  let cursor = nameOffset;
  view.setUint32(cursor, names.length, true);
  cursor += 4;
  for (const name of encoded) {
    view.setUint16(cursor, name.length, true);
    cursor += 2;
    bytes.set(name, cursor);
    cursor += name.length;
  }
  return buffer;
}

interface Nuisance {
  points: readonly { lng: number; lat: number }[];
  klass: number;
  severity?: number; // the byte, 0..255; full when omitted
}

// HWAY: one single-ring polygon per line, then (v2) a class byte and (v3) a severity byte per line.
function encodeHway(lines: readonly Nuisance[], format = 3): ArrayBuffer {
  const HEADER_BYTES = 40;
  const body: number[] = [];
  for (const { points } of lines) {
    body.push(1, 0); // one ring
    body.push(points.length & 0xff, (points.length >> 8) & 0xff, 0, 0);
    let previousX = 0;
    let previousY = 0;
    for (const { lng, lat } of points) {
      const x = Math.round((lng - ORIGIN_LNG) / SCALE);
      const y = Math.round((lat - ORIGIN_LAT) / SCALE);
      writeVarint(body, x - previousX);
      writeVarint(body, y - previousY);
      previousX = x;
      previousY = y;
    }
  }
  const trailing = [
    ...(format >= 2 ? lines.map(({ klass }) => klass) : []),
    ...(format >= 3 ? lines.map(({ severity }) => severity ?? 255) : []),
  ];
  const buffer = new ArrayBuffer(HEADER_BYTES + body.length + trailing.length);
  const bytes = new Uint8Array(buffer);
  const view = new DataView(buffer);
  bytes.set(new TextEncoder().encode("HWAY"));
  view.setUint16(4, format, true);
  view.setUint16(6, HEADER_BYTES, true);
  view.setUint32(8, lines.length, true);
  view.setFloat64(16, ORIGIN_LNG, true);
  view.setFloat64(24, ORIGIN_LAT, true);
  view.setFloat64(32, SCALE, true);
  bytes.set(body, HEADER_BYTES);
  bytes.set(trailing, HEADER_BYTES + body.length);
  return buffer;
}

// A road east along one latitude, `from` to `to` in thousandths of a degree.
function road(from: number, to: number): { lng: number; lat: number }[] {
  return Array.from({ length: to - from + 1 }, (_, step) => ({
    lng: -74 + (from + step) / 1000,
    lat: 40.7,
  }));
}

test("pieces of one class and severity meeting end to end become one line", () => {
  const { features } = highwayFeatures(
    decodeHighways(
      encodeHway([
        { points: road(0, 2), klass: 1, severity: 200 },
        { points: road(2, 4).reverse(), klass: 1, severity: 200 },
        { points: road(4, 6), klass: 2, severity: 200 },
      ]),
    ),
  );
  expect(
    features.map(({ geometry }) => geometry.coordinates.length).sort(),
  ).toEqual([3, 5]);
  const chained = features.find(
    ({ geometry }) => geometry.coordinates.length === 5,
  );
  const lngs = chained?.geometry.coordinates.map(([lng]) => lng) ?? [];
  const ascending = [...lngs].sort((left, right) => left - right);
  expect([lngs, [...lngs].reverse()]).toContainEqual(ascending);
});

test("a nuisance line is drawn at its severity's opacity, faintest first", () => {
  const { features } = highwayFeatures(
    decodeHighways(
      encodeHway([
        { points: road(0, 2), klass: 0, severity: 255 },
        { points: road(10, 12), klass: 0, severity: 0 },
        { points: road(20, 22), klass: 0, severity: 64 },
      ]),
    ),
  );
  expect(features).toHaveLength(2);
  const [faint, full] = [...features].sort(
    (left, right) => left.properties.order - right.properties.order,
  );
  expect(levelOpacity(full.properties.level)).toBe(1);
  expect(levelOpacity(faint.properties.level)).toBe(0.44);
});

test("highways draw in four layers, faintest first", () => {
  expect(LINE_LAYERS.highways).toHaveLength(4);
  const opacities = LINE_LAYERS.highways.map((_, level) => levelOpacity(level));
  expect(opacities).toEqual([...opacities].sort((left, right) => left - right));
  expect(opacities.at(-1)).toBe(1);
});

test("a road's width at tile zoom 0 is its meters over the ground a pixel covers there", () => {
  const { features } = highwayFeatures(
    decodeHighways(encodeHway([{ points: road(0, 2), klass: 0 }])),
  );
  const metersPerPx = 156_543.033_92 * Math.cos((40.7 * Math.PI) / 180);
  expect(features[0].properties["width-z0"]).toBeCloseTo(25 / metersPerPx, 12);
});

// The service worker can serve a cached older blob to fresh JS.
test("a v1 blob reads as all motorway at full severity", () => {
  const decoded = decodeHighways(
    encodeHway([{ points: road(0, 2), klass: 4 }], 1),
  );
  expect(decoded.classes).toEqual(new Uint8Array(1));
  expect(decoded.severities[0]).toBe(1);
});

test("a v2 blob reads each line at its class's severity", () => {
  const decoded = decodeHighways(
    encodeHway([{ points: road(0, 2), klass: 4 }], 2),
  );
  expect(decoded.classes).toEqual(Uint8Array.of(4));
  expect(decoded.severities[0]).toBeCloseTo(0.086, 5);
});

test("a route takes its operator's color, and an unknown one the layer's", () => {
  const crossing = road(0, 20).map(({ lng, lat }) => ({ lng, lat: lat - 0.1 }));
  const { features } = ferryFeatures(
    decodeFerries(
      encodeFerr([
        { route: "Astoria", points: crossing },
        {
          route: "Nowhere",
          points: crossing.map(({ lng, lat }) => ({ lng, lat: lat - 0.05 })),
        },
      ]),
    ),
  );
  const colors = new Set(
    features.map(({ properties }) => properties["color-light"]),
  );
  expect(colors).toEqual(new Set(["#ff6b00", FERRY_COLOR.light]));
  expect(
    features.find(
      ({ properties }) => properties["color-light"] === FERRY_COLOR.light,
    )?.properties["color-dark"],
  ).toBe(FERRY_COLOR.dark);
});
