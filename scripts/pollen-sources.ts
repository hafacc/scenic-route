// data/pollen/<id>.bin, magic `PLNS`: every inventory tree with a genus, its slot and its emission,
// for the tiler's pollen-field pass. Layout in scripts/README.md.

import { createHash } from "node:crypto";
import type { PollenLayer, PollenSlot } from "./manifest";
import {
  emissionOf,
  NAMED_GENERA,
  NAMED_SLOTS,
  NO_POLLEN_SLOT,
  OTHER_COMMON,
  OTHER_KEY,
  OTHER_SLOT,
  type PollenCity,
  pollenKeyOf,
  slotColors,
  typicalDays,
  UNNAMED_WEIGHT,
} from "./pollen-rules";

// The source file's magic and layout version.
export const POLLEN_MAGIC = "PLNS";
export const POLLEN_FORMAT = 1;
const HEADER_BYTES = 12;
const RECORD_BYTES = 12;
const COORD_E7 = 1e7;
// The emission field's unit, so a sapling's fraction of a billion survives the integer.
const EMISSION_UNITS_PER_BILLION = 10;
const MAX_EMISSION = 0xffff;
// The crown byte, as the TREE file's: decimeters of radius.
const DECIMETERS_PER_METER = 10;

// One tree as the source file carries it.
export interface PollenRecord {
  lng: number;
  lat: number;
  crownDm: number;
  slot: number; // 0..10 emitting, NO_POLLEN_SLOT otherwise
  emission: number; // units of 0.1 billion; 0 unless emitting
}

// A city's slots before the palette is picked, with the total emission for the build's log.
export type RankedSlot = Omit<PollenSlot, "color"> & { emission: number };

// What the fetch half hands on: the file's bytes and the slot table.
export interface PollenSources {
  bytes: Uint8Array;
  count: number;
  slots: RankedSlot[];
}

// A written source file as the manifest step reads it.
export interface PollenSummary {
  file: string;
  count: number;
  bytes: number;
  sha256: string;
  slots: RankedSlot[];
}

// The trees a city's pollen is drawn from, as the fetch half holds them before the genus collapse.
export interface PollenTrees {
  length: number;
  lat: Float64Array;
  lng: Float64Array;
  genus: Uint16Array; // into `genera`; 0 is unknown
  genera: readonly string[];
}

// Encodes records into the PLNS layout.
export function encodePollen(records: readonly PollenRecord[]): Uint8Array {
  const bytes = new Uint8Array(HEADER_BYTES + records.length * RECORD_BYTES);
  const view = new DataView(bytes.buffer);
  for (let index = 0; index < 4; index++) {
    bytes[index] = POLLEN_MAGIC.charCodeAt(index);
  }
  view.setUint16(4, POLLEN_FORMAT, true);
  view.setUint16(6, 0, true);
  view.setUint32(8, records.length, true);
  records.forEach((record, index) => {
    const offset = HEADER_BYTES + index * RECORD_BYTES;
    view.setInt32(offset, Math.round(record.lng * COORD_E7), true);
    view.setInt32(offset + 4, Math.round(record.lat * COORD_E7), true);
    view.setUint8(offset + 8, record.crownDm);
    view.setUint8(offset + 9, record.slot);
    view.setUint16(offset + 10, record.emission, true);
  });
  return bytes;
}

// Decodes a PLNS file, failing on a wrong magic, version or length.
export function decodePollen(bytes: Uint8Array): PollenRecord[] {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const magic = String.fromCharCode(...bytes.subarray(0, 4));
  if (magic !== POLLEN_MAGIC || view.getUint16(4, true) !== POLLEN_FORMAT) {
    throw new Error(`not a ${POLLEN_MAGIC} v${POLLEN_FORMAT} file`);
  }
  const count = view.getUint32(8, true);
  if (bytes.byteLength !== HEADER_BYTES + count * RECORD_BYTES) {
    throw new Error(
      `${POLLEN_MAGIC}: ${count} records need a different length`,
    );
  }
  return Array.from({ length: count }, (_, index) => {
    const offset = HEADER_BYTES + index * RECORD_BYTES;
    return {
      lng: view.getInt32(offset, true) / COORD_E7,
      lat: view.getInt32(offset + 4, true) / COORD_E7,
      crownDm: view.getUint8(offset + 8),
      slot: view.getUint8(offset + 9),
      emission: view.getUint16(offset + 10, true),
    };
  });
}

// A city's named slots in flowering order, then "other", from tree counts per pollen key; "other"
// is always slot 10, so a city with fewer than ten named genera leaves a gap before it.
export function rankSlots(
  city: PollenCity,
  counts: ReadonlyMap<string, number>,
): string[] {
  const present = NAMED_GENERA.map((entry) => entry.key).filter(
    (key) => (counts.get(key) ?? 0) > 0,
  );
  const top = present
    .sort((left, right) => (counts.get(right) ?? 0) - (counts.get(left) ?? 0))
    .slice(0, NAMED_SLOTS);
  // Ties on the peak go to the earlier start, then the commoner genus.
  const order = top
    .map((key) => ({ key, days: typicalDays(city, key) }))
    .sort(
      (left, right) =>
        left.days[1] - right.days[1] ||
        left.days[0] - right.days[0] ||
        (counts.get(right.key) ?? 0) - (counts.get(left.key) ?? 0),
    )
    .map(({ key }) => key);
  return [...order, OTHER_KEY];
}

// The quantized emission a tree of this key and crown writes.
export function emissionUnits(key: string, crownRadiusM: number): number {
  const area = Math.PI * crownRadiusM * crownRadiusM;
  return Math.min(
    MAX_EMISSION,
    Math.max(0, Math.round(emissionOf(key, area) * EMISSION_UNITS_PER_BILLION)),
  );
}

// The source file and slot table for a city's on-land inventory trees and their crowns.
export function pollenSources(
  city: PollenCity,
  trees: PollenTrees,
  crownRadiusM: Float64Array,
): PollenSources {
  const keyOfGenus = trees.genera.map((genus) =>
    genus === "" ? null : pollenKeyOf(city, genus),
  );
  const counts = new Map<string, number>();
  for (let tree = 0; tree < trees.length; tree++) {
    const key = keyOfGenus[trees.genus[tree]];
    if (key !== null) {
      counts.set(key, (counts.get(key) ?? 0) + 1);
    }
  }
  const order = rankSlots(city, counts);
  const slotNumbers = order.map((key, index) =>
    key === OTHER_KEY ? OTHER_SLOT : index,
  );
  const slotOfKey = new Map(
    order.map((key, index) => [key, slotNumbers[index]]),
  );

  const records: PollenRecord[] = [];
  const slotCount = new Float64Array(OTHER_SLOT + 1);
  const slotEmission = new Float64Array(OTHER_SLOT + 1);
  let crownArea = 0;
  for (let tree = 0; tree < trees.length; tree++) {
    const genus = trees.genus[tree];
    if (genus !== 0) {
      const key = keyOfGenus[genus];
      const slot =
        key === null ? NO_POLLEN_SLOT : (slotOfKey.get(key) ?? OTHER_SLOT);
      const radius = crownRadiusM[tree];
      const emission = key === null ? 0 : emissionUnits(key, radius);
      crownArea += Math.PI * radius * radius;
      if (slot !== NO_POLLEN_SLOT) {
        slotCount[slot] += 1;
        slotEmission[slot] += emission / EMISSION_UNITS_PER_BILLION;
      }
      records.push({
        lng: trees.lng[tree],
        lat: trees.lat[tree],
        crownDm: Math.min(
          255,
          Math.max(0, Math.round(radius * DECIMETERS_PER_METER)),
        ),
        slot,
        emission,
      });
    }
  }

  const slots = order.map((key, index) => ({
    slot: slotNumbers[index],
    key,
    common:
      key === OTHER_KEY
        ? OTHER_COMMON
        : (NAMED_GENERA.find((entry) => entry.key === key)?.common ?? key),
    count: slotCount[slotNumbers[index]],
    typical: typicalDays(city, key),
    emission: Math.round(slotEmission[slotNumbers[index]]),
    mix: crownArea > 0 ? slotEmission[slotNumbers[index]] / crownArea : 0,
  }));
  return { bytes: encodePollen(records), count: records.length, slots };
}

// The manifest's `field.pollen` for a written file, colored against the city's genus wash.
export function pollenLayer(
  sources: PollenSummary,
  washGenera: readonly string[],
): PollenLayer {
  const colors = slotColors(
    sources.slots.map((slot) => slot.key),
    washGenera,
  );
  return {
    file: sources.file,
    format: POLLEN_FORMAT,
    count: sources.count,
    bytes: sources.bytes,
    sha256: sources.sha256,
    slots: sources.slots.map(({ emission: _, ...slot }, index) => ({
      ...slot,
      color: colors[index],
    })),
    unnamedWeight: UNNAMED_WEIGHT,
  };
}

// The sha256 the manifest records for a source file.
export function sha256Of(bytes: Uint8Array): string {
  return createHash("sha256").update(bytes).digest("hex");
}
