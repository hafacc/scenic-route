// Golden place search: the web's search, reverse naming and shared-text lookup over each region's
// shipped index, written to shared/fixtures/search/<city>.json for crates/core/tests/golden_search.rs.
//   bun run golden-search [cities…]
// Reads search/<city>.bin.gz and addresses/<city>.bin.gz under public/ (PUBLIC points a second
// workspace at the main checkout's copy) and never builds anything. Both inputs are copied to
// shared/fixtures/search/sources/, since the answers hold only for these exact bytes and the live
// index moves monthly.

import { createHash } from "node:crypto";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { gunzipSync } from "node:zlib";
import { CITIES, type City } from "../src/cities";
import {
  ADDRESS_RESULT_TYPE,
  type GeocodeResult,
  INDEX_RESULT_TYPE,
  localDisplayName,
  resolveSharedQuery,
  STREET_RESULT_TYPE,
  SUBWAY_RESULT_TYPE,
} from "../src/geocode";
import { formatHouseNumber } from "../src/search/address-format";
import {
  type AddressIndex,
  decodeAddresses,
  streetAddresses,
} from "../src/search/addresses";
import { reverseCity } from "../src/search/reverse";
import { tokenize } from "../src/search/search-format";
import {
  type CityHit,
  decodeSearchIndex,
  docName,
  type SearchCenter,
  type SearchIndex,
  searchCity,
} from "../src/search/search-query";
import { sharedDestinationText, sharedQueries } from "../src/share-target";
import { FIXTURES_DIR, writeFixture } from "./shared-json";

const PUBLIC_DIR = process.env.PUBLIC ?? join(import.meta.dirname, "../public");
const SOURCES_DIR = join(FIXTURES_DIR, "search/sources");

const SEED = 20261202;
// MAX_LOCAL_RESULTS in src/geocode.ts, which the rows are asked with; the hits use DEFAULT_LIMIT.
const ROW_LIMIT = 8;
const HIT_LIMIT = 20;
const PREFIXES = 40;
const TYPOS = 30;
const DOORS = 25;
const BOROUGH_DOORS = 15;
const NAMES = 25;
const REVERSE_POINTS = 100;
const SHARED_CASES = 20;
// How far a reverse point is moved off the document or door it was drawn from.
const NEAR_DOC_METERS = 300;
const NEAR_DOOR_METERS = 80;
const METERS_PER_DEGREE = 111_320;

// The queries of src/search/golden.test.ts, per city.
const GOLDEN_QUERIES: Readonly<Record<string, readonly string[]>> = {
  nyc: [
    "5 Av",
    "shake sh",
    "shake shak",
    "Prospect Park",
    "prosepct park",
    "Williamsburg",
    "312 Court St",
    "312 corut st",
    "Katz's Delicatessen E Houston St",
    "bryant park",
    "katzs delicatesen e houston st",
    "Peter Luger",
    "peter lugar",
    "fifth avenue",
    "fifth ave",
    "Metropolitan Museum of Art",
    "Museum of Modern Art",
    "New York Botanical Garden",
    "Bronx Zoo",
  ],
  sf: ["Ferry Building", "992 Valencia St", "tartine bakery", "tartine bakry"],
  stl: [
    "Forest Park",
    "Missouri Botanical Garden",
    "Union Station",
    "Forest Park DeBaliviere",
    "4651 Maryland Ave",
    "7700 Forsyth Blvd",
    "Amtrak",
    "St. Louis Zoo",
  ],
  phl: [
    "1234 Market St",
    "Reading Terminal Market",
    "30th Street Station",
    "69th Street Transit Center",
    "401 Market St Camden",
    "Rittenhouse Square",
    "1100 S 9th St",
    "reading terminl market",
    "Liberty Bell",
    "University of Pennsylvania",
    "Philadelphia Museum of Art",
    "Franklin Institute",
    "Lincoln Financial Field",
    "Adventure Aquarium",
  ],
};

// Inputs the native side cannot get wrong but must agree on: nothing, one letter, punctuation.
const EDGE_QUERIES: readonly string[] = ["", " ", "p", "a.", "zzzzqx", "12"];

// mulberry32, as scripts/golden-routes.ts seeds its trips.
function seededRandom(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let mixed = state;
    mixed = Math.imul(mixed ^ (mixed >>> 15), mixed | 1);
    mixed ^= mixed + Math.imul(mixed ^ (mixed >>> 7), mixed | 61);
    return ((mixed ^ (mixed >>> 14)) >>> 0) / 4294967296;
  };
}

interface Loaded {
  city: City;
  index: SearchIndex;
  addresses: AddressIndex;
  inputs: Record<string, { sha256: string; bytes: number }>;
}

async function load(city: City): Promise<Loaded> {
  const inputs: Record<string, { sha256: string; bytes: number }> = {};
  const read = async (path: string): Promise<Uint8Array> => {
    const bytes = await readFile(join(PUBLIC_DIR, path));
    inputs[path] = {
      sha256: createHash("sha256").update(bytes).digest("hex"),
      bytes: bytes.byteLength,
    };
    const kept = join(SOURCES_DIR, path);
    await mkdir(dirname(kept), { recursive: true });
    await writeFile(kept, bytes);
    return new Uint8Array(gunzipSync(bytes));
  };
  const index = decodeSearchIndex(await read(`search/${city.id}.bin.gz`));
  const addresses = decodeAddresses(await read(`addresses/${city.id}.bin.gz`));
  return { city, index, addresses, inputs };
}

// The type searchPlaces gives a hit (src/geocode.ts:localResultType).
function resultType(hit: CityHit): string {
  if (hit.exact !== null) {
    return ADDRESS_RESULT_TYPE;
  } else if (hit.kind === "station") {
    return SUBWAY_RESULT_TYPE;
  } else if (hit.kind === "street") {
    return STREET_RESULT_TYPE;
  } else {
    return INDEX_RESULT_TYPE;
  }
}

// searchPlaces without the worker and the cache: the same index answer, through the same rules.
function placeRows(
  loaded: Loaded,
  query: string,
  center: SearchCenter,
): GeocodeResult[] {
  const trimmed = query.trim();
  if (!trimmed) {
    return [];
  }
  const hits = searchCity(loaded.index, loaded.addresses, {
    text: trimmed,
    center,
    limit: ROW_LIMIT,
  });
  const results: GeocodeResult[] = [];
  const listed = new Set<string>();
  const streets = new Set<string>();
  for (const hit of hits) {
    const displayName = localDisplayName(hit, loaded.city.id);
    const bare = hit.exact === null && hit.kind === "street";
    if (listed.has(displayName) || (bare && streets.has(hit.name))) {
      continue;
    }
    listed.add(displayName);
    if (bare) {
      streets.add(hit.name);
    }
    results.push({
      placeId: "",
      lat: hit.lat,
      lng: hit.lng,
      displayName,
      type: resultType(hit),
      exact: hit.exact === true,
    });
  }
  return results;
}

function rowRecord(row: GeocodeResult): unknown[] {
  return [row.displayName, row.type, row.lat, row.lng, row.exact];
}

function hitRecord(hit: CityHit): unknown[] {
  return [
    hit.kind,
    hit.name,
    hit.label,
    hit.lat,
    hit.lng,
    hit.score,
    hit.category,
    hit.exact,
  ];
}

function pick<T>(items: readonly T[], random: () => number): T {
  return items[Math.floor(random() * items.length)];
}

// A document that search can find: one with a word in its name.
function findableName(loaded: Loaded, random: () => number): string {
  for (;;) {
    const name = docName(
      loaded.index,
      Math.floor(random() * loaded.index.docCount),
    );
    if (tokenize(name).length > 0) {
      return name;
    }
  }
}

const LETTERS = "abcdefghijklmnopqrstuvwxyz";

// One edit of a letter: dropped, replaced, doubled in another letter, or swapped with the next.
function typo(name: string, random: () => number): string {
  const at = Math.floor(random() * Math.max(name.length - 1, 1));
  const kind = Math.floor(random() * 4);
  const letter = pick([...LETTERS], random);
  if (kind === 0) {
    return `${name.slice(0, at)}${name.slice(at + 1)}`;
  } else if (kind === 1) {
    return `${name.slice(0, at)}${letter}${name.slice(at + 1)}`;
  } else if (kind === 2) {
    return `${name.slice(0, at)}${letter}${name.slice(at)}`;
  } else {
    return `${name.slice(0, at)}${name.slice(at + 1, at + 2)}${name.slice(at, at + 1)}${name.slice(at + 2)}`;
  }
}

interface Door {
  number: string;
  street: string; // as the city publishes it
  pretty: string;
  place: string;
  lat: number;
  lng: number;
}

function randomDoor(loaded: Loaded, random: () => number): Door {
  const { addresses } = loaded;
  for (;;) {
    const street = Math.floor(random() * addresses.streetName.length);
    const run = streetAddresses(addresses, street);
    if (run.length === 0) {
      continue;
    }
    const address = pick(run, random);
    const nameId = addresses.streetName[street];
    return {
      number: formatHouseNumber(address.number),
      street: addresses.sourceNames[nameId],
      pretty: addresses.names[nameId],
      place: addresses.places[addresses.streetPlace[street]] ?? "",
      lat: address.lat,
      lng: address.lng,
    };
  }
}

function queriesFor(loaded: Loaded, random: () => number): string[] {
  const queries: string[] = [
    ...(GOLDEN_QUERIES[loaded.city.id] ?? []),
    ...EDGE_QUERIES,
  ];
  for (let count = 0; count < NAMES; count += 1) {
    queries.push(findableName(loaded, random));
  }
  for (let count = 0; count < PREFIXES; count += 1) {
    const name = findableName(loaded, random);
    const length = 2 + Math.floor(random() * 11);
    queries.push(name.slice(0, length));
  }
  for (let count = 0; count < TYPOS; count += 1) {
    queries.push(typo(findableName(loaded, random), random));
  }
  for (let count = 0; count < DOORS; count += 1) {
    const door = randomDoor(loaded, random);
    // As the sign writes it, as the list prints it, and one number off.
    const shown = pick([door.street, door.pretty], random);
    const number =
      random() < 0.25
        ? String(Number.parseInt(door.number, 10) + 2)
        : door.number;
    queries.push(`${number} ${shown}`);
  }
  for (let count = 0; count < BOROUGH_DOORS; count += 1) {
    const door = randomDoor(loaded, random);
    const tail =
      door.place === "" ? "" : `${pick([", ", " "], random)}${door.place}`;
    queries.push(`${door.number} ${door.pretty}${tail}`);
  }
  return [...new Set(queries)];
}

function corner(city: City): SearchCenter {
  const { north, south, east, west } = city.bounds;
  return {
    lat: south + 0.75 * (north - south),
    lng: west + 0.75 * (east - west),
  };
}

// reverseGeocode's label (src/geocode.ts), without the worker.
function reverseLabel(hit: ReturnType<typeof reverseCity>): string | null {
  if (hit === null) {
    return null;
  }
  const name = hit.at ? hit.name : `near ${hit.name}`;
  return [name, hit.label].filter(Boolean).join(", ");
}

function moved(
  at: SearchCenter,
  meters: number,
  random: () => number,
): SearchCenter {
  const bearing = random() * 2 * Math.PI;
  const distance = random() * meters;
  const north = (Math.cos(bearing) * distance) / METERS_PER_DEGREE;
  const east =
    (Math.sin(bearing) * distance) /
    (METERS_PER_DEGREE * Math.cos((at.lat * Math.PI) / 180));
  const round = (value: number): number => Math.round(value * 1e6) / 1e6;
  return { lat: round(at.lat + north), lng: round(at.lng + east) };
}

function reversePoints(loaded: Loaded, random: () => number): SearchCenter[] {
  const { north, south, east, west } = loaded.city.bounds;
  const points: SearchCenter[] = [];
  for (let count = 0; count < REVERSE_POINTS; count += 1) {
    const draw = count % 5;
    if (draw < 2) {
      const doc = Math.floor(random() * loaded.index.docCount);
      points.push(
        moved(
          {
            lat: loaded.index.latUnits[doc] / 1e5,
            lng: loaded.index.lngUnits[doc] / 1e5,
          },
          NEAR_DOC_METERS,
          random,
        ),
      );
    } else if (draw < 4) {
      points.push(moved(randomDoor(loaded, random), NEAR_DOOR_METERS, random));
    } else {
      points.push(
        moved(
          {
            lat: south + random() * (north - south),
            lng: west + random() * (east - west),
          },
          0,
          random,
        ),
      );
    }
  }
  return points;
}

const LINKS = [
  "https://maps.app.goo.gl/AbC123",
  "maps.app.goo.gl/xYz789",
  "https://www.google.com/maps/place/x",
  "www.example.com",
];

// What a maps app shares: a name, a door, both, a link beside them, and a title.
function sharedCases(
  loaded: Loaded,
  random: () => number,
): { text: string; title: string }[] {
  const cases: { text: string; title: string }[] = [];
  for (let count = 0; count < SHARED_CASES; count += 1) {
    const name = findableName(loaded, random);
    const door = randomDoor(loaded, random);
    const address = `${door.number} ${door.pretty}`;
    const link = pick(LINKS, random);
    const shape = count % 5;
    if (shape === 0) {
      cases.push({ text: `${name}, ${address} ${link}`, title: "" });
    } else if (shape === 1) {
      cases.push({ text: `${address}, ${door.place || "USA"}`, title: "" });
    } else if (shape === 2) {
      cases.push({ text: link, title: name });
    } else if (shape === 3) {
      cases.push({ text: `${name} — ${link} — ${address}`, title: "Maps" });
    } else {
      cases.push({
        text: `${typo(name, random)}, ${link}, ${address}`,
        title: "",
      });
    }
  }
  return cases;
}

async function writeCity(loaded: Loaded): Promise<void> {
  const random = seededRandom(SEED + loaded.city.id.charCodeAt(0));
  const centers = { center: loaded.city.center, corner: corner(loaded.city) };
  const queries = queriesFor(loaded, random).flatMap((text) =>
    Object.entries(centers).map(([from, center]) => ({
      text,
      from,
      hits: searchCity(loaded.index, loaded.addresses, {
        text,
        center,
        limit: HIT_LIMIT,
      }).map(hitRecord),
      rows: placeRows(loaded, text, center).map(rowRecord),
    })),
  );
  const reverse = reversePoints(loaded, random).map((at) => {
    const hit = reverseCity(loaded.index, loaded.addresses, at);
    return {
      at,
      hit:
        hit === null
          ? null
          : [
              hit.kind,
              hit.name,
              hit.label,
              hit.lat,
              hit.lng,
              hit.meters,
              hit.at,
            ],
      label: reverseLabel(hit),
    };
  });
  const shared = await Promise.all(
    sharedCases(loaded, random).map(async ({ text, title }) => {
      const words = sharedDestinationText(new URLSearchParams({ text, title }));
      const found =
        words === null
          ? null
          : await resolveSharedQuery(words, loaded.city.id, async (query) =>
              placeRows(loaded, query, loaded.city.center),
            );
      return {
        text,
        title,
        words,
        readings: words === null ? [] : sharedQueries(words),
        found:
          found === null
            ? null
            : {
                query: found.query,
                rows: found.results.map(rowRecord),
                exact: found.exact === null ? null : rowRecord(found.exact),
              },
      };
    }),
  );
  const path = await writeFixture(`search/${loaded.city.id}.json`, {
    city: loaded.city.id,
    seed: SEED,
    // Paths under sources/; the answers hold only for these exact bytes.
    inputs: loaded.inputs,
    centers,
    hitLimit: HIT_LIMIT,
    rowLimit: ROW_LIMIT,
    // hits: [kind, name, label, lat, lng, score, category, exact]; rows: [text, type, lat, lng, exact]
    queries,
    // hit: [kind, name, label, lat, lng, meters, at]
    reverse,
    shared,
  });
  const size = (await readFile(path)).byteLength;
  console.log(
    `${loaded.city.id}: ${queries.length} queries, ${reverse.length} reverse points, ${shared.length} shared texts; ${(size / 1024).toFixed(0)} KiB`,
  );
}

const wanted = process.argv.slice(2);
for (const city of CITIES) {
  if (wanted.length === 0 || wanted.includes(city.id)) {
    await writeCity(await load(city));
  }
}
