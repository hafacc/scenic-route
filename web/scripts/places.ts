// Overture places is CDLA-Permissive-2.0: the license text must travel with the data.

import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { gunzipSync } from "node:zlib";
import { type DuckDBConnection, DuckDBInstance } from "@duckdb/node-api";
import {
  type HouseNumber,
  parseHouseNumber,
} from "../src/search/address-format";
import { decodeAddresses, streetAddresses } from "../src/search/addresses";
import { cached } from "./cache";
import { haversineMeters } from "./geometry";
import { DATA_DIR } from "./paths";
import type { Coord } from "./socrata";

const PLACES_DIR = join(DATA_DIR, "places");
// Duplicated in scripts/search-index.ts, since importing this module would load DuckDB there.
const NEIGHBORHOOD_SUFFIX = "-neighborhoods.jsonl";
const ADDRESS_DIR = join(import.meta.dirname, "..", "public", "addresses");

// Pinned for local runs; the monthly job overrides it, since Overture keeps only two releases.
const PINNED_RELEASE = "2026-12-16.0";
const OVERTURE_RELEASE = process.env.OVERTURE_RELEASE || PINNED_RELEASE;
const OVERTURE_BUCKET = "s3://overturemaps-us-west-2/release";
const PLACES_PARQUET = `${OVERTURE_BUCKET}/${OVERTURE_RELEASE}/theme=places/type=place/*.parquet`;
const DIVISIONS_PARQUET = `${OVERTURE_BUCKET}/${OVERTURE_RELEASE}/theme=divisions/type=division_area/*.parquet`;
// A division is the named point; a division_area is the outline.
const DIVISION_PARQUET = `${OVERTURE_BUCKET}/${OVERTURE_RELEASE}/theme=divisions/type=division/*.parquet`;

// The tier is nesting, not fame: Williamsburg, Harlem and Times Square are microhoods.
const NEIGHBORHOOD_SUBTYPES = ["macrohood", "neighborhood", "microhood"];

// Administrative units Overture files as neighborhoods; only the name gives them away.
const NOT_A_NEIGHBORHOOD = /\bcommunity (board|district)\b/i;

// Duplicates sit within 1.2 km; the nearest real pair (the two Chelseas) is 10 km apart.
const SAME_NEIGHBORHOOD_METERS = 2000;

// Below this, names turn into phone numbers and half-transcribed shopfronts.
const MIN_CONFIDENCE = 0.5;

const CLOSED = "permanently_closed";

// A shared street name can join a place to another borough's house; wide enough for a campus gate.
const MAX_JOIN_METERS = 1000;

// A generic point is where sources file a place they could only place in the city (37.7749,
// -122.4194 is "San Francisco"). Unrelated places stack on it, and their own addresses name doors
// across the city or abroad; a building's tenants stack too, but name its one street.
const STACK_METERS = 2;
const MIN_STACK = 6;
// An address puts a place elsewhere when it joins a door this far off, or joins none at all.
const ELSEWHERE_METERS = 300;
// A place whose address joins this near is at the point, and stays even on a generic one.
const HERE_METERS = 150;
const MIN_ELSEWHERE = 5;
// The share of those elsewhere that must name different streets.
const MIN_STREET_SHARE = 0.8;
// Below one place at the point per five elsewhere; any more and it is a building.
const HERE_PER_ELSEWHERE = 0.2;
// Two words, so "W 39 ST" and "W 4 ST" differ and "4 EMBARCADERO CTR STE 1400" folds into its suites.
const STREET_KEY_WORDS = 2;
const LOGGED_NAMES = 6;

// Gazetteers file a town or a borough to the whole arcminute (37°47', 122°25' for San Francisco).
// A park or a lake big enough to be filed there may really span it.
const OPEN_GROUND =
  /^(?:park|national_park|state_park|beach|forest|nature_reserve|botanical_garden|memorial_park|lake|river|bay|island|mountain|natural_feature|.*_park)$/;

// A chain's listing filed on a sibling branch's pin: Overture's "Doubletree-Union Station" sits on
// the Forest Park DoubleTree, whose own listing joins that door, and names 1820 Market St.
const BRANCH_METERS = 30;
// A first word starting this few names in the region is a brand, not "The", "Dr" or "New".
const MAX_BRAND_NAMES = 10;
// A house this close in number on the address's street, near the pin, says the pin is right.
const NEARBY_NUMBERS = 100;

export interface PlaceRow {
  name: string;
  category: string | null;
  lat: number;
  lng: number;
  // The address file's spelling, not Overture's; null on both where the place didn't join.
  street: string | null;
  houseNumber: HouseNumber | null;
  // Overture's, from 0 to 1; which of a park filed twice leads a search.
  confidence: number;
}

export interface NeighborhoodRow {
  name: string;
  lat: number;
  lng: number;
}

interface RawPlace {
  name: string;
  category: string | null;
  lat: number;
  lng: number;
  address: string | null;
  confidence: number;
  status: string | null;
}

// Applied to both sides of the join, so a wrong fold can't invent a match.
const STREET_WORDS: Readonly<Record<string, string>> = {
  AVENUE: "AVE",
  STREET: "ST",
  ROAD: "RD",
  BOULEVARD: "BLVD",
  PLACE: "PL",
  DRIVE: "DR",
  PARKWAY: "PKWY",
  TERRACE: "TER",
  COURT: "CT",
  LANE: "LN",
  HIGHWAY: "HWY",
  PLAZA: "PLZ",
  SQUARE: "SQ",
  TURNPIKE: "TPKE",
  EXPRESSWAY: "EXPY",
  CIRCLE: "CIR",
  ALLEY: "ALY",
  SAINT: "ST",
  NORTH: "N",
  SOUTH: "S",
  EAST: "E",
  WEST: "W",
};

// NYC files "W 39 ST" for "W 39th St"; SF files "03 ST" and drops apostrophes that NYC keeps.
export function normalizeStreet(text: string): string {
  return text
    .toUpperCase()
    .replace(/[.,']/g, "")
    .replace(/([0-9])(?:ST|ND|RD|TH)\b/g, "$1")
    .split(/\s+/)
    .filter((word) => word !== "")
    .map((word) => STREET_WORDS[word] ?? word.replace(/^0+(?=[0-9])/, ""))
    .join(" ");
}

// Overture's spelling -> the address file's, each checked against the published street list.
const STREET_ALIASES: Readonly<Record<string, string>> = {
  "Grand Concourse": "Grand Conc",
  "Beach Channel Dr": "Bch Channel Dr",
  "MacDougal St": "Mac Dougal St",
  "MacDougal Aly": "Mac Dougal Aly",
  "Crossbay Blvd": "Cross Bay Blvd",
  "Fashion Ave": "7 Ave", // honorary
  "Bayshore Blvd": "Bay Shore Blvd",
  "La Playa St": "La Playa",
  "South Park St": "South Park",
  Embarcadero: "The Embarcadero",
  "Cesar Chavez": "Cesar Chavez St",
};

const ALIASED_STREETS = new Map(
  Object.entries(STREET_ALIASES).map(([overture, published]) => [
    normalizeStreet(overture),
    normalizeStreet(published),
  ]),
);

// "305 W 39th St Ste 210": the address file carries no units.
const UNIT_TAIL =
  /\s+(?:(?:STE|SUITE|APT|UNIT|FL|FLOOR|RM|ROOM|BLDG|LBBY|PH|BSMT|SPC)\b|#).*$/i;

export interface SplitAddress {
  number: HouseNumber;
  street: string; // normalized, ready to look up
}

// A US address is one line, number first; parks get lines like "Ocean Beach Parking".
export function splitAddress(freeform: string): SplitAddress | null {
  const match = /^\s*([0-9]{1,7}(?:\s*-\s*[0-9]{1,4})?[A-Za-z]?)\s+(.+)$/.exec(
    freeform,
  );
  if (match === null) {
    return null;
  } else {
    const number = parseHouseNumber(match[1]);
    const street = normalizeStreet(match[2].replace(UNIT_TAIL, ""));
    if (number === null || street === "") {
      return null;
    } else {
      return { number, street };
    }
  }
}

export interface PlacedAddress extends Coord {
  number: HouseNumber;
}

// Keeps its street's own spelling: "S ST" in the Bronx and Manhattan's "SOUTH ST" fold to one key.
interface StreetHouse extends PlacedAddress {
  street: string;
}

export interface StreetAddresses {
  // A list per number, since boroughs merge and NYC has a 312 on more than one Court Street.
  numbers: Map<string, StreetHouse[]>;
  // Apart from `numbers`, so "12610" prefers a real 12610 over a 126-10.
  runTogether: Map<string, StreetHouse[]>;
}

export type PlaceAddressIndex = Map<string, StreetAddresses>;

function numberKey({ major, minor, suffix }: HouseNumber): string {
  return `${major}/${minor}/${suffix}`;
}

function addHouse(
  houses: Map<string, StreetHouse[]>,
  key: string,
  address: StreetHouse,
): void {
  const existing = houses.get(key);
  if (existing === undefined) {
    houses.set(key, [address]);
  } else {
    existing.push(address);
  }
}

// Overture writes Queens' "126-10" either way; the minor's padding is restored, so "25-07" is 2507.
function runTogetherKey(number: HouseNumber): string | null {
  if (number.minor === 0) {
    return null;
  } else {
    const digits = `${number.major}${String(number.minor).padStart(2, "0")}`;
    return numberKey({
      major: Number(digits),
      minor: 0,
      suffix: number.suffix,
    });
  }
}

// Boroughs merge by name, since that's all an address line gives; the join settles them by distance.
export function buildAddressIndex(
  streets: Iterable<{ name: string; addresses: Iterable<PlacedAddress> }>,
): PlaceAddressIndex {
  const index: PlaceAddressIndex = new Map();
  for (const { name, addresses } of streets) {
    const key = normalizeStreet(name);
    let street = index.get(key);
    if (street === undefined) {
      street = { numbers: new Map(), runTogether: new Map() };
      index.set(key, street);
    }
    for (const address of addresses) {
      const house = { ...address, street: name };
      addHouse(street.numbers, numberKey(house.number), house);
      const alias = runTogetherKey(house.number);
      if (alias !== null) {
        addHouse(street.runTogether, alias, house);
      }
    }
  }
  return index;
}

function lookUpStreet(
  address: SplitAddress,
  index: PlaceAddressIndex,
): StreetAddresses | undefined {
  const alias = ALIASED_STREETS.get(address.street);
  return (
    index.get(address.street) ??
    (alias === undefined ? undefined : index.get(alias))
  );
}

export interface JoinedAddress {
  street: string; // the matched house's own, as the address file spells it
  houseNumber: HouseNumber;
  meters: number; // judged against MAX_JOIN_METERS by the caller
}

// `at` is the only thing that tells the boroughs' same-named streets apart.
export function matchAddress(
  freeform: string,
  at: Coord,
  index: PlaceAddressIndex,
): JoinedAddress | null {
  const split = splitAddress(freeform);
  if (split === null) {
    return null;
  }
  const street = lookUpStreet(split, index);
  const key = numberKey(split.number);
  // A house of that number outranks a hyphenated one that happens to spell it.
  const houses = street?.numbers.get(key) ?? street?.runTogether.get(key);
  if (street === undefined || houses === undefined) {
    return null;
  } else {
    let nearest = houses[0];
    let meters = haversineMeters(at, nearest);
    for (const house of houses) {
      const distance = haversineMeters(at, house);
      if (distance < meters) {
        nearest = house;
        meters = distance;
      }
    }
    return { street: nearest.street, houseNumber: nearest.number, meters };
  }
}

interface Division {
  name: string;
  subtype: string;
}

// The box only prefilters the parquet; the divisions' outlines decide.
interface Source {
  id: string;
  name: string;
  west: number;
  south: number;
  east: number;
  north: number;
  // NYC is a locality of all five boroughs; SF is a county, whose land class leaves out the bay.
  divisions: readonly Division[];
}

const locality = (name: string): Division => ({ name, subtype: "locality" });

const SOURCES: readonly Source[] = [
  {
    id: "nyc",
    name: "New York",
    west: -74.3,
    south: 40.47,
    east: -73.68,
    north: 40.93,
    divisions: [locality("New York")],
  },
  {
    id: "sf",
    name: "San Francisco",
    west: -122.53,
    south: 37.69,
    east: -122.34,
    north: 37.84,
    divisions: [{ name: "San Francisco", subtype: "county" }],
  },
  // Overture files the independent city as a county; the corridor's unincorporated pockets have no division.
  {
    id: "stl",
    name: "St. Louis",
    west: -90.46,
    south: 38.53,
    east: -90.03,
    north: 38.78,
    divisions: [
      { name: "Saint Louis", subtype: "county" },
      ...[
        "Beverly Hills",
        "Brentwood",
        "Clayton",
        "East Saint Louis",
        "Frontenac",
        "Glendale",
        "Hanley Hills",
        "Hillsdale",
        "Huntleigh",
        "Kirkwood",
        "Ladue",
        "Maplewood",
        "Marlborough",
        "Oakland",
        "Olivette",
        "Pagedale",
        "Richmond Heights",
        "Rock Hill",
        "Shrewsbury",
        "University City",
        "Uplands Park",
        "Velda City",
        "Velda Village Hills",
        "Vinita Park",
        "Warson Woods",
        "Webster Groves",
        "Wellston",
      ].map(locality),
    ],
  },
  {
    id: "phl",
    name: "Philadelphia",
    west: -75.34,
    south: 39.86,
    east: -74.95,
    north: 40.14,
    divisions: [
      "Philadelphia",
      "Upper Darby",
      "Millbourne",
      "East Lansdowne",
      "Camden",
    ].map(locality),
  },
];

function sqlText(value: string): string {
  return `'${value.replace(/'/g, "''")}'`;
}

// Intersection, not containment: SF's county polygon reaches out to the Farallon Islands.
// A row per division; land divisions don't overlap, so no place joins two.
function outlineSql(source: Source): string {
  const matches = source.divisions
    .map(
      ({ name, subtype }) =>
        `(subtype = ${sqlText(subtype)} AND names.primary = ${sqlText(name)})`,
    )
    .join(" OR ");
  return `SELECT names.primary AS name, geometry FROM read_parquet(${sqlText(DIVISIONS_PARQUET)})
    WHERE country = 'US'
      AND (${matches})
      AND class = 'land'
      AND bbox.xmin < ${source.east} AND bbox.xmax > ${source.west}
      AND bbox.ymin < ${source.north} AND bbox.ymax > ${source.south}`;
}

function placesSql(source: Source): string {
  return `WITH outline AS (${outlineSql(source)})
    SELECT
      place.names.primary AS name,
      place.taxonomy.primary AS category,
      ST_Y(place.geometry) AS lat,
      ST_X(place.geometry) AS lng,
      place.addresses[1].freeform AS address,
      place.confidence AS confidence,
      place.operating_status AS status
    FROM read_parquet(${sqlText(PLACES_PARQUET)}) AS place, outline
    WHERE place.bbox.xmin > ${source.west} AND place.bbox.xmax < ${source.east}
      AND place.bbox.ymin > ${source.south} AND place.bbox.ymax < ${source.north}
      AND place.names.primary IS NOT NULL
      AND ST_Contains(outline.geometry, place.geometry)`;
}

function neighborhoodsSql(source: Source): string {
  const subtypes = NEIGHBORHOOD_SUBTYPES.map(sqlText).join(", ");
  return `WITH outline AS (${outlineSql(source)})
    SELECT
      area.names.primary AS name,
      ST_Y(area.geometry) AS lat,
      ST_X(area.geometry) AS lng
    FROM read_parquet(${sqlText(DIVISION_PARQUET)}) AS area, outline
    WHERE area.country = 'US'
      AND area.subtype IN (${subtypes})
      AND area.bbox.xmin > ${source.west} AND area.bbox.xmax < ${source.east}
      AND area.bbox.ymin > ${source.south} AND area.bbox.ymax < ${source.north}
      AND area.names.primary IS NOT NULL
      AND ST_Contains(outline.geometry, area.geometry)`;
}

// Sorted first, so which of a repeated pair survives doesn't depend on parquet order.
export function toNeighborhoods(
  rows: readonly NeighborhoodRow[],
): NeighborhoodRow[] {
  const kept: NeighborhoodRow[] = [];
  const ordered = [...rows].sort(
    (left, right) =>
      left.name.localeCompare(right.name) ||
      left.lat - right.lat ||
      left.lng - right.lng,
  );
  for (const row of ordered) {
    if (NOT_A_NEIGHBORHOOD.test(row.name)) {
      continue;
    }
    const twice = kept.some(
      (other) =>
        other.name === row.name &&
        haversineMeters(other, row) <= SAME_NEIGHBORHOOD_METERS,
    );
    if (!twice) {
      kept.push(row);
    }
  }
  return kept;
}

async function connect(): Promise<DuckDBConnection> {
  const instance = await DuckDBInstance.create(":memory:");
  const connection = await instance.connect();
  await connection.run(
    "INSTALL httpfs; LOAD httpfs; INSTALL spatial; LOAD spatial; SET s3_region='us-west-2';",
  );
  return connection;
}

function text(value: unknown): string | null {
  return typeof value === "string" && value !== "" ? value : null;
}

function coordinate(value: unknown, field: string): number {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    throw new Error(`a place came back with no ${field}`);
  } else {
    return value;
  }
}

// Cached against the query, so a changed release, box or outline misses.
async function fetchPlaces(
  connection: DuckDBConnection,
  source: Source,
): Promise<RawPlace[]> {
  const sql = placesSql(source);
  return await cached(`places.${source.id}`, sql, async () => {
    const outlines = await connection.runAndReadAll(
      `SELECT name, count(*) AS found FROM (${outlineSql(source)}) GROUP BY name`,
    );
    const found = new Map(
      outlines
        .getRowObjects()
        .map((row) => [String(row.name), Number(row.found)]),
    );
    // Overture renames divisions between releases, which would silently clip every place away.
    const wrong = source.divisions.filter(({ name }) => found.get(name) !== 1);
    if (wrong.length > 0) {
      const counts = wrong.map(
        ({ name }) => `${found.get(name) ?? 0} named ${name}`,
      );
      throw new Error(`${source.name}: ${counts.join(", ")}; expected 1 each`);
    }
    const reader = await connection.runAndReadAll(sql);
    return reader.getRowObjects().map((row) => ({
      name: String(row.name),
      category: text(row.category),
      lat: coordinate(row.lat, "latitude"),
      lng: coordinate(row.lng, "longitude"),
      address: text(row.address),
      confidence: typeof row.confidence === "number" ? row.confidence : 0,
      status: text(row.status),
    }));
  });
}

async function fetchNeighborhoods(
  connection: DuckDBConnection,
  source: Source,
): Promise<NeighborhoodRow[]> {
  const sql = neighborhoodsSql(source);
  return await cached(`neighborhoods.${source.id}`, sql, async () => {
    const reader = await connection.runAndReadAll(sql);
    return reader.getRowObjects().map((row) => ({
      name: String(row.name),
      lat: coordinate(row.lat, "latitude"),
      lng: coordinate(row.lng, "longitude"),
    }));
  });
}

// The shipped file, not the city's export, so a place joins to the spelling the client looks up.
async function loadAddressIndex(cityId: string): Promise<PlaceAddressIndex> {
  const gzipped = await readFile(join(ADDRESS_DIR, `${cityId}.bin.gz`));
  const addresses = decodeAddresses(gunzipSync(gzipped));
  return buildAddressIndex(
    addresses.streetName.entries().map(([street, name]) => ({
      name: addresses.sourceNames[name],
      addresses: streetAddresses(addresses, street),
    })),
  );
}

/** A place as the generic-point check sees it. */
export interface StackedPlace extends Coord {
  /** The address line as the source gives it. */
  address: string | null;
  /** The door the address joined, at any distance; null where it joined none. */
  joined: JoinedAddress | null;
  /** The source's category. */
  category: string | null;
}

/** A place as the misfiled-branch check sees it. */
export interface ListedPlace extends StackedPlace {
  /** The listed name. */
  name: string;
  /** The source's confidence, from 0 to 1. */
  confidence: number;
}

/** A point where sources file places they could only place in the city. */
export interface GenericPoint extends Coord {
  /** Indexes into the places, of those filed on the point that are not at it. */
  dropped: number[];
}

// The street an address names, or its first words where it names none the address file knows.
function streetKey(place: StackedPlace): string | null {
  let street: string;
  if (place.joined !== null) {
    street = normalizeStreet(place.joined.street);
  } else if (place.address !== null) {
    street =
      splitAddress(place.address)?.street ?? normalizeStreet(place.address);
  } else {
    return null;
  }
  const key = street.split(" ").slice(0, STREET_KEY_WORDS).join(" ");
  return key === "" ? null : key;
}

// A lookup of the other places within `meters` of a place, by index. One cosine, the region's
// smallest, keeps every cell at least `meters` wide.
function nearbyFinder(
  places: readonly Coord[],
  meters: number,
): (index: number) => number[] {
  const metersPerDegree = 111_320;
  const widest = Math.max(0, ...places.map(({ lat }) => Math.abs(lat)));
  const cosine = Math.cos((widest * Math.PI) / 180);
  const cell = (place: Coord): [number, number] => [
    Math.floor((place.lat * metersPerDegree) / meters),
    Math.floor((place.lng * metersPerDegree * cosine) / meters),
  ];
  const cells = new Map<string, number[]>();
  places.forEach((place, index) => {
    const key = cell(place).join();
    const members = cells.get(key);
    if (members === undefined) {
      cells.set(key, [index]);
    } else {
      members.push(index);
    }
  });
  return (index) => {
    const place = places[index];
    const [row, column] = cell(place);
    const near: number[] = [];
    for (let rowStep = -1; rowStep <= 1; rowStep += 1) {
      for (let columnStep = -1; columnStep <= 1; columnStep += 1) {
        for (const other of cells.get(
          `${row + rowStep},${column + columnStep}`,
        ) ?? []) {
          if (
            other !== index &&
            haversineMeters(place, places[other]) <= meters
          ) {
            near.push(other);
          }
        }
      }
    }
    return near;
  };
}

// Places within STACK_METERS of each other, chained, as lists of indexes.
function stacks(places: readonly Coord[]): number[][] {
  const parent = places.map((_, place) => place);
  const root = (place: number): number => {
    let at = place;
    while (parent[at] !== at) {
      parent[at] = parent[parent[at]];
      at = parent[at];
    }
    return at;
  };
  const nearby = nearbyFinder(places, STACK_METERS);
  places.forEach((_, index) => {
    for (const other of nearby(index)) {
      parent[root(other)] = root(index);
    }
  });
  const grouped = new Map<number, number[]>();
  places.forEach((_, index) => {
    const key = root(index);
    const members = grouped.get(key);
    if (members === undefined) {
      grouped.set(key, [index]);
    } else {
      members.push(index);
    }
  });
  return [...grouped.values()];
}

// The whole arcminute within STACK_METERS of a place, if any.
function wholeArcminute({ lat, lng }: Coord): Coord | null {
  const point = {
    lat: Math.round(lat * 60) / 60,
    lng: Math.round(lng * 60) / 60,
  };
  return haversineMeters({ lat, lng }, point) <= STACK_METERS ? point : null;
}

/** Finds the points where sources file places they could only place in the city. */
// Judged from the places' own addresses, not a list of coordinates: every source has its own point.
// A place on a whole arcminute needs no addresses, nor a stack, unless it is open ground; one whose
// address is at the point stays.
export function genericPoints(places: readonly StackedPlace[]): GenericPoint[] {
  const isHere = (index: number) => {
    const joined = places[index].joined;
    return joined !== null && joined.meters <= HERE_METERS;
  };
  const points: GenericPoint[] = [];
  const taken = new Set<number>();
  for (const stack of stacks(places)) {
    const here = stack.filter(isHere);
    const elsewhere: string[] = [];
    for (const index of stack) {
      const place = places[index];
      const key = streetKey(place);
      if (
        key !== null &&
        (place.joined === null || place.joined.meters > ELSEWHERE_METERS)
      ) {
        elsewhere.push(key);
      }
    }
    const scattered =
      stack.length >= MIN_STACK &&
      elsewhere.length >= MIN_ELSEWHERE &&
      new Set(elsewhere).size >= MIN_STREET_SHARE * elsewhere.length &&
      here.length < HERE_PER_ELSEWHERE * elsewhere.length;
    const dropped = stack.filter((index) => !here.includes(index));
    if (scattered && dropped.length > 0) {
      const [first] = stack;
      points.push({
        lat: places[first].lat,
        lng: places[first].lng,
        dropped,
      });
      for (const index of dropped) {
        taken.add(index);
      }
    }
  }
  const gazetteer = new Map<string, GenericPoint>();
  places.forEach((place, index) => {
    const point = wholeArcminute(place);
    if (
      point === null ||
      taken.has(index) ||
      isHere(index) ||
      (place.category !== null && OPEN_GROUND.test(place.category))
    ) {
      return;
    }
    const key = `${point.lat},${point.lng}`;
    const existing = gazetteer.get(key);
    if (existing === undefined) {
      gazetteer.set(key, { ...point, dropped: [index] });
    } else {
      existing.dropped.push(index);
    }
  });
  return [...points, ...gazetteer.values()];
}

function firstWord(name: string): string {
  return (
    name
      .toLowerCase()
      .split(/[^\p{L}\p{N}]+/u)
      .find(Boolean) ?? ""
  );
}

// The numbers a house goes by: Queens' "8-57" may be filed as 857.
function numberValues(number: HouseNumber): number[] {
  const values = [number.major];
  const runTogether = runTogetherKey(number);
  if (runTogether !== null) {
    values.push(Number(runTogether.split("/")[0]));
  }
  return values;
}

// Whether the address's street has a house near the pin numbered close to the address's own: a
// door the address file lacks, or a corner listed on its side street.
function numberedNearby(
  address: SplitAddress,
  at: Coord,
  index: PlaceAddressIndex,
): boolean {
  const own = numberValues(address.number);
  for (const houses of lookUpStreet(address, index)?.numbers.values() ?? []) {
    for (const house of houses) {
      if (
        haversineMeters(at, house) <= HERE_METERS &&
        numberValues(house.number).some((value) =>
          own.some((ownValue) => Math.abs(value - ownValue) <= NEARBY_NUMBERS),
        )
      ) {
        return true;
      }
    }
  }
  return false;
}

/** Finds brand listings filed on a sibling branch's pin, by index. */
// Listings whose address names a door on another street, filed within BRANCH_METERS of a surer
// listing of the same brand whose address joins its pin: the brand's other branch, misfiled. A
// listing named after its own street ("Belden Taverna" on Belden Pl), or whose street passes the
// pin near its number, is where it says.
export function misfiledBranches(
  places: readonly ListedPlace[],
  addresses: PlaceAddressIndex,
): number[] {
  const brands = new Map<string, number>();
  for (const { name } of places) {
    const brand = firstWord(name);
    brands.set(brand, (brands.get(brand) ?? 0) + 1);
  }
  const misfiled: number[] = [];
  const nearby = nearbyFinder(places, BRANCH_METERS);
  places.forEach((place, index) => {
    const brand = firstWord(place.name);
    const own = place.address === null ? null : splitAddress(place.address);
    if (
      own === null ||
      brand === "" ||
      (brands.get(brand) ?? 0) > MAX_BRAND_NAMES ||
      (place.joined !== null && place.joined.meters <= MAX_JOIN_METERS) ||
      own.street.toLowerCase().split(" ").includes(brand)
    ) {
      return;
    }
    const sibling = nearby(index).some((other) => {
      const { joined, confidence, name } = places[other];
      if (joined === null) {
        return false;
      }
      // Either may carry a suffix the other lacks: "St Louis Galleria" and "ST LOUIS GALLERIA ST".
      const street = normalizeStreet(joined.street);
      return (
        joined.meters <= HERE_METERS &&
        confidence > place.confidence &&
        firstWord(name) === brand &&
        joined.houseNumber.major !== own.number.major &&
        !own.street.startsWith(street) &&
        !street.startsWith(own.street)
      );
    });
    if (sibling && !numberedNearby(own, place, addresses)) {
      misfiled.push(index);
    }
  });
  return misfiled;
}

interface Summary {
  fetched: number;
  kept: number;
  joined: number;
  tooFar: number;
  categories: number;
  generic: (Coord & { names: string[] })[];
  branches: string[];
}

function toRows(
  places: readonly RawPlace[],
  index: PlaceAddressIndex,
): { rows: PlaceRow[]; summary: Summary } {
  // Overture's row order is not stable between reads, and later steps keep the first of a tie.
  const kept = places
    .filter(
      (place) => place.confidence >= MIN_CONFIDENCE && place.status !== CLOSED,
    )
    .sort(
      (left, right) =>
        left.lat - right.lat ||
        left.lng - right.lng ||
        left.name.localeCompare(right.name) ||
        (left.address ?? "").localeCompare(right.address ?? "") ||
        (left.category ?? "").localeCompare(right.category ?? "") ||
        right.confidence - left.confidence,
    );
  const matches = kept.map((place) =>
    place.address === null ? null : matchAddress(place.address, place, index),
  );
  const listed = kept.map((place, at) => ({
    name: place.name,
    lat: place.lat,
    lng: place.lng,
    address: place.address,
    joined: matches[at],
    category: place.category,
    confidence: place.confidence,
  }));
  const generic = genericPoints(listed);
  const dropped = new Set(generic.flatMap((point) => point.dropped));
  const branches = misfiledBranches(listed, index).filter(
    (at) => !dropped.has(at),
  );
  for (const at of branches) {
    dropped.add(at);
  }
  const rows: PlaceRow[] = [];
  const categories = new Set<string>();
  let joined = 0;
  let tooFar = 0;
  kept.forEach((place, at) => {
    if (dropped.has(at)) {
      return;
    }
    const match = matches[at];
    const address =
      match !== null && match.meters <= MAX_JOIN_METERS ? match : null;
    if (address !== null) {
      joined += 1;
    } else if (match !== null) {
      tooFar += 1;
    }
    if (place.category !== null) {
      categories.add(place.category);
    }
    rows.push({
      name: place.name,
      category: place.category,
      lat: place.lat,
      lng: place.lng,
      street: address?.street ?? null,
      houseNumber: address?.houseNumber ?? null,
      confidence: place.confidence,
    });
  });
  return {
    rows,
    summary: {
      fetched: places.length,
      kept: rows.length,
      joined,
      tooFar,
      categories: categories.size,
      generic: generic.map(({ lat, lng, dropped }) => ({
        lat,
        lng,
        names: dropped.map((at) => kept[at].name),
      })),
      branches: branches.map((at) => kept[at].name),
    },
  };
}

/** Write one city's place list, or every city's. */
export async function updatePlaces(only: string | null): Promise<void> {
  await mkdir(PLACES_DIR, { recursive: true });
  const connection = await connect();
  for (const source of SOURCES.filter(
    ({ id }) => only === null || id === only,
  )) {
    console.error(
      `places: reading ${source.name} from Overture ${OVERTURE_RELEASE}`,
    );
    const places = await fetchPlaces(connection, source);
    const index = await loadAddressIndex(source.id);
    const { rows, summary } = toRows(places, index);
    const lines = rows.map((row) => JSON.stringify(row));
    await writeFile(
      join(PLACES_DIR, `${source.id}.jsonl`),
      `${lines.join("\n")}\n`,
    );
    const found = await fetchNeighborhoods(connection, source);
    const neighborhoods = toNeighborhoods(found);
    await writeFile(
      join(PLACES_DIR, `${source.id}${NEIGHBORHOOD_SUFFIX}`),
      `${neighborhoods.map((row) => JSON.stringify(row)).join("\n")}\n`,
    );
    const rate = ((100 * summary.joined) / summary.kept).toFixed(1);
    console.error(
      `places: ${source.id}: ${summary.fetched} in the city, ${summary.kept} kept, ` +
        `${summary.joined} joined to an address (${rate}%), ` +
        `${summary.kept - summary.joined} with coordinates only, ` +
        `${summary.tooFar} of those a house too far off to be theirs, ` +
        `${summary.categories} categories, ` +
        `${neighborhoods.length} neighborhoods of ${found.length} named parts`,
    );
    for (const { lat, lng, names } of summary.generic) {
      console.error(
        `places: ${source.id}: dropped ${names.length} on the generic point ` +
          `${lat.toFixed(5)},${lng.toFixed(5)}: ${names.slice(0, LOGGED_NAMES).join("; ")}`,
      );
    }
    console.error(
      `places: ${source.id}: dropped ${summary.branches.length} branches filed on a sibling's pin: ` +
        summary.branches.slice(0, LOGGED_NAMES).join("; "),
    );
  }
  connection.closeSync();
}

if (import.meta.main) {
  await updatePlaces(process.argv[2] ?? null);
}
