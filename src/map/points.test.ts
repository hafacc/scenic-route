import { expect, test } from "bun:test";
import { decodePoints, pointFeatures } from "./points";

function writeVarint(bytes: number[], value: number): void {
  let zigzag = (value << 1) ^ (value >> 31);
  do {
    const byte = zigzag & 0x7f;
    zigzag >>>= 7;
    bytes.push(zigzag === 0 ? byte : byte | 0x80);
  } while (zigzag !== 0);
}

// The tiler's LMRK/ARTW blob: header, zigzag-varint deltas, then a u16-length UTF-8 name per point.
function encodePoints(
  magic: string,
  places: readonly { lng: number; lat: number; name: string }[],
): ArrayBuffer {
  const HEADER_BYTES = 40;
  const originLng = -75;
  const originLat = 40;
  const scale = 1e-7;
  const body: number[] = [];
  let previousX = 0;
  let previousY = 0;
  for (const { lng, lat } of places) {
    const quantizedX = Math.round((lng - originLng) / scale);
    const quantizedY = Math.round((lat - originLat) / scale);
    writeVarint(body, quantizedX - previousX);
    writeVarint(body, quantizedY - previousY);
    previousX = quantizedX;
    previousY = quantizedY;
  }
  const encoder = new TextEncoder();
  const encodedNames = places.map(({ name }) => encoder.encode(name));
  const nameBytes = encodedNames.reduce(
    (total, name) => total + 2 + name.length,
    0,
  );
  const buffer = new ArrayBuffer(HEADER_BYTES + body.length + nameBytes);
  const bytes = new Uint8Array(buffer);
  const view = new DataView(buffer);
  for (let index = 0; index < 4; index++) {
    bytes[index] = magic.charCodeAt(index);
  }
  view.setUint16(6, HEADER_BYTES, true);
  view.setUint32(8, places.length, true);
  view.setFloat64(16, originLng, true);
  view.setFloat64(24, originLat, true);
  view.setFloat64(32, scale, true);
  bytes.set(body, HEADER_BYTES);
  let offset = HEADER_BYTES + body.length;
  for (const name of encodedNames) {
    view.setUint16(offset, name.length, true);
    offset += 2;
    bytes.set(name, offset);
    offset += name.length;
  }
  return buffer;
}

const PLACES = [
  { lng: -73.9857, lat: 40.7484, name: "Empire State Building" },
  { lng: -73.9681, lat: 40.7794, name: "" },
  {
    lng: -73.9632,
    lat: 40.7794,
    name: "Café des Artistes, West Sixty-Seventh",
  },
];

test("a blob reads back as the places it was written from", () => {
  const points = decodePoints(encodePoints("LMRK", PLACES), "LMRK");
  expect(points.names).toEqual(PLACES.map(({ name }) => name));
  for (const [index, { lng, lat }] of PLACES.entries()) {
    expect(points.lngs[index]).toBeCloseTo(lng, 6);
    expect(points.lats[index]).toBeCloseTo(lat, 6);
  }
});

test("a blob of another overlay is refused", () => {
  expect(() => decodePoints(encodePoints("ARTW", PLACES), "LMRK")).toThrow();
});

test("each point is a feature named as shown, ranked in file order", () => {
  const { features } = pointFeatures(
    decodePoints(encodePoints("ARTW", PLACES), "ARTW"),
  );
  expect(features.map(({ properties }) => properties.rank)).toEqual([0, 1, 2]);
  expect(features[1].properties.name).toBe("");
  expect(features[2].properties.name.endsWith("…")).toBe(true);
  expect(features[0].geometry.coordinates[0]).toBeCloseTo(PLACES[0].lng, 6);
});
