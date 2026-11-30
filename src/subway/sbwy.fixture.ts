// Builds SBWY blobs for the station layer's tests.

/** The fixture's quantization origin and step. */
export const ORIGIN_LNG = -74.1;
export const ORIGIN_LAT = 40.6;
export const SCALE = 1e-6;

function writeVarint(bytes: number[], value: number): void {
  let zigzag = (value << 1) ^ (value >> 31);
  do {
    const byte = zigzag & 0x7f;
    zigzag >>>= 7;
    bytes.push(zigzag === 0 ? byte : byte | 0x80);
  } while (zigzag !== 0);
}

/** One route of a fixture feed. */
export interface Route {
  color: string; // six hex digits
  shortName: string;
  lines: readonly (readonly { lng: number; lat: number }[])[];
}

/** One station record of a fixture feed. */
export interface Station {
  lng: number;
  lat: number;
  name: string;
  routes: number;
  complex?: number; // 0, the feed publishing no transfers, unless a test is about the complexes
}

/** Encode a feed in the SBWY layout of scripts/README.md. */
export function encodeSbwy(
  routes: readonly Route[],
  stations: readonly Station[],
): ArrayBuffer {
  const HEADER_BYTES = 60;
  const encoder = new TextEncoder();
  const names: string[] = [];
  const nameId = (name: string) => {
    const seen = names.indexOf(name);
    return seen < 0 ? names.push(name) - 1 : seen;
  };
  const quantize = (value: number, origin: number) =>
    Math.round((value - origin) / SCALE);

  const geometry: number[] = [];
  const lineRecords: { offset: number; count: number; route: number }[] = [];
  const routeRecords: {
    color: string;
    short: number;
    long: number;
    first: number;
    count: number;
  }[] = [];
  for (const [index, route] of routes.entries()) {
    const first = lineRecords.length;
    for (const points of route.lines) {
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
      lineRecords.push({ offset, count: points.length, route: index });
    }
    routeRecords.push({
      color: route.color,
      short: nameId(route.shortName),
      long: nameId(`${route.shortName} line`),
      first,
      count: lineRecords.length - first,
    });
  }
  const stationRecords = stations.map((station) => ({
    ...station,
    nameId: nameId(station.name),
  }));

  const routeTable = HEADER_BYTES;
  const lineTable = routeTable + routeRecords.length * 16;
  const stationTable = lineTable + lineRecords.length * 8;
  const geometryOffset = stationTable + stationRecords.length * 20;
  const nameOffset = geometryOffset + Math.ceil(geometry.length / 4) * 4;
  const encoded = names.map((name) => encoder.encode(name));
  const nameBytes = encoded.reduce((total, name) => total + 2 + name.length, 4);

  const buffer = new ArrayBuffer(nameOffset + nameBytes);
  const bytes = new Uint8Array(buffer);
  const view = new DataView(buffer);
  bytes.set(encoder.encode("SBWY"));
  view.setUint16(4, 3, true);
  view.setUint16(6, HEADER_BYTES, true);
  view.setUint32(8, routeRecords.length, true);
  view.setUint32(12, lineRecords.length, true);
  view.setFloat64(16, ORIGIN_LNG, true);
  view.setFloat64(24, ORIGIN_LAT, true);
  view.setFloat64(32, SCALE, true);
  view.setUint32(40, stationRecords.length, true);
  view.setUint32(44, geometryOffset, true);
  view.setUint32(48, geometry.length, true);
  view.setUint32(52, nameOffset, true);
  view.setUint32(56, nameBytes, true);

  routeRecords.forEach(({ color, short, long, first, count }, index) => {
    const record = routeTable + index * 16;
    for (let channel = 0; channel < 3; channel++) {
      bytes[record + channel] = Number.parseInt(
        color.slice(channel * 2, channel * 2 + 2),
        16,
      );
      bytes[record + 3 + channel] = 0xff;
    }
    view.setUint16(record + 6, short, true);
    view.setUint16(record + 8, long, true);
    view.setUint16(record + 10, first, true);
    view.setUint16(record + 12, count, true);
    view.setUint16(record + 14, index, true);
  });
  lineRecords.forEach(({ offset, count, route }, index) => {
    const record = lineTable + index * 8;
    view.setUint32(record, offset, true);
    view.setUint16(record + 4, count, true);
    view.setUint16(record + 6, route, true);
  });
  stationRecords.forEach(
    ({ lng, lat, nameId: name, routes: mask, complex }, index) => {
      const record = stationTable + index * 20;
      view.setInt32(record, quantize(lng, ORIGIN_LNG), true);
      view.setInt32(record + 4, quantize(lat, ORIGIN_LAT), true);
      view.setUint32(record + 8, name, true);
      view.setUint32(record + 12, mask, true);
      view.setUint32(record + 16, complex ?? 0, true);
    },
  );
  bytes.set(geometry, geometryOffset);
  let cursor = nameOffset;
  view.setUint32(cursor, names.length, true);
  cursor += 4;
  for (const name of encoded) {
    view.setUint16(cursor, name.length, true);
    bytes.set(name, cursor + 2);
    cursor += 2 + name.length;
  }
  return buffer;
}
