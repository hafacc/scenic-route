// The files the golden tests read, and which cities they check.

import { test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { gunzipSync } from "node:zlib";
import manifest from "../tree-cover/manifest.json";
import { type AddressIndex, decodeAddresses } from "./addresses";
import { decodeSearchIndex, type SearchIndex } from "./search-query";

/** A point on the ground. */
export interface Point {
  /** Degrees north. */
  lat: number;
  /** Degrees east. */
  lng: number;
}

/** A city's files, each read when first asked for. */
export interface City {
  /** Its search index. */
  readonly index: SearchIndex;
  /** Its house numbers. */
  readonly addresses: AddressIndex;
  /** Where its map opens. */
  readonly center: Point;
  /** `test`, or a skip when `TEST_CITY` names another city. */
  readonly test: (label: string, body: () => void) => void;
}

// The kept index, or the one under PUBLIC: the monthly job tests what it just built.
const DATA_DIR =
  process.env.PUBLIC ??
  join(import.meta.dirname, "../../../shared/fixtures/search/sources");

function artifact(name: string): Uint8Array {
  return new Uint8Array(gunzipSync(readFileSync(join(DATA_DIR, name))));
}

function once<Value>(read: () => Value): () => Value {
  let kept: { value: Value } | undefined;
  return () => {
    kept ??= { value: read() };
    return kept.value;
  };
}

/** A city's files under test; `TEST_CITY` narrows a run to one city, whose files are then the only ones read. */
export function testCity(cityId: string): City {
  // Derived the way src/cities.ts derives it, so a bounds change moves both together.
  const bounds = manifest.cities.find(({ id }) => id === cityId)?.bounds;
  if (bounds === undefined) {
    throw new Error(`no city ${cityId} in the manifest`);
  }
  const index = once(() =>
    decodeSearchIndex(artifact(`search/${cityId}.bin.gz`)),
  );
  const addresses = once(() =>
    decodeAddresses(artifact(`addresses/${cityId}.bin.gz`)),
  );
  return {
    get index() {
      return index();
    },
    get addresses() {
      return addresses();
    },
    center: {
      lat: (bounds.north + bounds.south) / 2,
      lng: (bounds.east + bounds.west) / 2,
    },
    test: (process.env.TEST_CITY ?? cityId) === cityId ? test : test.skip,
  };
}
