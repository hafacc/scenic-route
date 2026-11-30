// Per-edge pollen rows from the tiler (crates/tiler/src/pollen_edges.rs), composited for one day
// with the map's own formula (src/tiles/pollen.ts), so the router charges what the map draws.

import { cityById } from "../cities";
import { fetchData } from "../data/url";
import {
  dayOfYear,
  type PollenTable,
  pollenLevels,
  pollenTable,
} from "../pollen/calendar";
import { fetchPollenFeed, seasonsFor } from "../pollen/feed";
import { DISPLAY_FULL, dequantize, fullScale, SLOTS } from "../pollen/scale";

const MAGIC = "PLNE";
const FORMAT_VERSION = 1;
const HEADER_BYTES = 12; // magic(4) + u16 version + u8 slot + u8 rows + u32 edgeCount

/** routing/pollen/<city>/index.json. */
export interface PollenIndex {
  version: 1;
  edgeCount: number;
  rows: number;
  full: number;
  maxByte: number[];
}

const HOUR_MS = 60 * 60 * 1000;

/** Rows leaned by the hour's wind near a route, and which row each hour of the walk reads. */
export interface PollenWind {
  /** One full row per distinct wind, the core with the near edges recomputed. */
  rows: Uint8Array[];
  /** Per hour from the departure's: a row index, or -1 for the core. */
  hourRow: readonly number[];
  /** The departure instant the hours count from. */
  departMs: number;
}

/** One day's pollen charge per edge. */
export class PollenField {
  /** The greatest attribute any edge carries on the core row. */
  readonly maxAttr: number;
  /** The rows the wind leans near the last planned route, or null for the core alone. */
  wind: PollenWind | null = null;

  constructor(
    readonly row: Uint8Array,
    readonly levels: readonly number[] = [],
    readonly layers: readonly number[] = [],
  ) {
    let max = 0;
    for (const byte of row) {
      max = byte > max ? byte : max;
    }
    this.maxAttr = max / 255;
  }

  /** The edge's attribute in [0, 1] for the hour the walk reaches it. */
  attrAt(edge: number, elapsedSeconds: number): number {
    const wind = this.wind;
    if (wind === null) {
      return this.row[edge] / 255;
    } else {
      const hour = Math.min(
        wind.hourRow.length - 1,
        Math.max(
          0,
          Math.floor((wind.departMs + elapsedSeconds * 1000) / HOUR_MS) -
            Math.floor(wind.departMs / HOUR_MS),
        ),
      );
      const index = wind.hourRow[hour];
      return (index < 0 ? this.row : wind.rows[index])[edge] / 255;
    }
  }
}

/** One edge's summed level, as the map sums a pixel's: each slot's value times its level. */
export function pollenTotal(
  bytes: ReadonlyMap<number, number>,
  levels: readonly number[],
): number {
  let total = 0;
  for (const [slot, byte] of bytes) {
    total += dequantize(byte, fullScale(slot)) * levels[slot];
  }
  return total;
}

/** The field from decoded slot rows and the day's levels; `rows` holds only the slots to count. */
export function compositePollen(
  rows: ReadonlyMap<number, Uint8Array>,
  levels: readonly number[],
  edgeCount: number,
  layers: readonly number[] = [],
): PollenField {
  const totals = new Float32Array(edgeCount);
  for (const [slot, row] of rows) {
    const level = levels[slot];
    if (level === 0) {
      continue;
    }
    const full = fullScale(slot);
    for (let edge = 0; edge < edgeCount; edge++) {
      const byte = row[edge];
      if (byte !== 0) {
        totals[edge] += dequantize(byte, full) * level;
      }
    }
  }
  const row = new Uint8Array(edgeCount);
  for (let edge = 0; edge < edgeCount; edge++) {
    row[edge] = Math.round(255 * Math.min(1, totals[edge] / DISPLAY_FULL));
  }
  return new PollenField(row, levels, layers);
}

/** One slot file's row after its header, checked against the graph's edge count. */
export function decodePollenRow(
  buffer: ArrayBuffer,
  slot: number,
  edgeCount: number,
): Uint8Array {
  const bytes = new Uint8Array(buffer);
  const view = new DataView(buffer);
  const magic = String.fromCharCode(bytes[0], bytes[1], bytes[2], bytes[3]);
  if (magic !== MAGIC || view.getUint16(4, true) !== FORMAT_VERSION) {
    throw new Error(`not a v${FORMAT_VERSION} pollen row`);
  } else if (bytes[6] !== slot) {
    throw new Error(`pollen row for slot ${bytes[6]}, asked for ${slot}`);
  }
  const count = view.getUint32(8, true);
  if (count !== edgeCount) {
    throw new Error(
      `pollen rows carry ${count} edges, the routing graph ${edgeCount}`,
    );
  }
  // The round core is the first row whatever the file carries after it.
  return new Uint8Array(buffer, HEADER_BYTES, edgeCount);
}

const indexes = new Map<string, Promise<PollenIndex>>();
const rowCache = new Map<string, Promise<Uint8Array>>();

function loadIndex(cityId: string): Promise<PollenIndex> {
  const cached = indexes.get(cityId);
  if (cached) {
    return cached;
  } else {
    const url = `routing/pollen/${cityId}/index.json`;
    const promise = fetchData(url)
      .then(async (response) => {
        if (!response.ok) {
          throw new Error(`${url}: ${response.status} ${response.statusText}`);
        }
        return (await response.json()) as PollenIndex;
      })
      .catch((error: unknown) => {
        indexes.delete(cityId);
        throw error;
      });
    indexes.set(cityId, promise);
    return promise;
  }
}

// Kept for the session: a toggle or a new day reuses the rows already read.
function loadRow(
  cityId: string,
  slot: number,
  edgeCount: number,
): Promise<Uint8Array> {
  const key = `${cityId}:${slot}`;
  const cached = rowCache.get(key);
  if (cached) {
    return cached;
  } else {
    const url = `routing/pollen/${cityId}/${slot}.bin.gz`;
    const promise = fetchData(url)
      .then(async (response) => {
        if (!response.ok || response.body === null) {
          throw new Error(`${url}: ${response.status} ${response.statusText}`);
        }
        // Gzipped because Pages serves .bin uncompressed.
        const unpacked = response.body.pipeThrough(
          new DecompressionStream("gzip"),
        );
        const buffer = await new Response(unpacked).arrayBuffer();
        return decodePollenRow(buffer, slot, edgeCount);
      })
      .catch((error: unknown) => {
        if (rowCache.get(key) === promise) {
          rowCache.delete(key);
        }
        throw error;
      });
    rowCache.set(key, promise);
    return promise;
  }
}

/** The day's levels for a city, from this year's feed when there is one; null without a table. */
export async function pollenLevelsOn(
  cityId: string,
  date: Date,
  off: ReadonlySet<string>,
): Promise<{
  table: PollenTable;
  levels: number[];
  layers: number[];
} | null> {
  const table = pollenTable(cityId);
  if (table === null) {
    return null;
  } else {
    const feed = await fetchPollenFeed(cityId);
    const { levels, layers } = pollenLevels(
      table,
      seasonsFor(feed, date.getFullYear()),
      dayOfYear(date),
      off,
    );
    return { table, levels, layers };
  }
}

/** The city's field for a day and toggle set; null when nothing switched on is in flower. */
export async function computePollenField(
  cityId: string,
  edgeCount: number,
  date: Date,
  off: ReadonlySet<string>,
): Promise<PollenField | null> {
  const day =
    cityById(cityId)?.overlays.includes("pollen") === true
      ? await pollenLevelsOn(cityId, date, off)
      : null;
  if (day === null) {
    return null;
  }
  const index = await loadIndex(cityId);
  if (index.edgeCount !== edgeCount) {
    throw new Error(
      `pollen index carries ${index.edgeCount} edges, the routing graph ${edgeCount}`,
    );
  }
  const slots = Array.from({ length: SLOTS }, (_, slot) => slot).filter(
    (slot) => day.levels[slot] > 0 && (index.maxByte[slot] ?? 0) > 0,
  );
  if (slots.length === 0) {
    return null;
  } else {
    const rows = await Promise.all(
      slots.map((slot) => loadRow(cityId, slot, edgeCount)),
    );
    return compositePollen(
      new Map(slots.map((slot, at) => [slot, rows[at]])),
      day.levels,
      edgeCount,
      day.layers,
    );
  }
}

/** The edge's pollen attribute, 0 with no field. */
export function pollenAttrOf(
  field: PollenField | null,
  edge: number,
  elapsedSeconds: number,
): number {
  return field ? field.attrAt(edge, elapsedSeconds) : 0;
}
