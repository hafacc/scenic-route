import { expect, test } from "bun:test";
import { buildGraph } from "../src/routing/ferry.fixture";
import { parseHouseNumber } from "../src/search/address-format";
import { type AddressIndex, decodeAddresses } from "../src/search/addresses";
import { unpackTokenInfo } from "../src/search/search-format";
import { decodeSearchIndex, searchNames } from "../src/search/search-query";
import { type AddressRow, encodeAddresses } from "./addresses";
import {
  buildDocs,
  encodeSearch,
  namedStreets,
  type PlaceArea,
  type PlaceRow,
  prominenceOf,
  streetTokens,
} from "./search-index";

const BROOKLYN = { lat: 40.686, lng: -73.995 };
const QUEENS = { lat: 40.75, lng: -73.87 };

function address(
  street: string,
  place: string,
  number: string,
  at: { lat: number; lng: number },
): AddressRow {
  const parsed = parseHouseNumber(number);
  if (parsed === null) {
    throw new Error(`${number} is not a house number`);
  }
  return { street, place, number: parsed, ...at };
}

function addressFile(rows: readonly AddressRow[]): AddressIndex {
  return decodeAddresses(encodeAddresses(rows).bytes);
}

function placeRow(overrides: Partial<PlaceRow> = {}): PlaceRow {
  return {
    name: "Somewhere",
    category: null,
    ...BROOKLYN,
    street: null,
    houseNumber: null,
    confidence: 1,
    ...overrides,
  };
}

test("a place on a name two boroughs share is filed under the nearer one", () => {
  const addresses = addressFile([
    address("COURT ST", "Brooklyn", "312", BROOKLYN),
    address("COURT ST", "Brooklyn", "320", BROOKLYN),
    address("COURT ST", "Queens", "312", QUEENS),
    address("COURT ST", "Queens", "320", QUEENS),
  ]);
  const { docs } = buildDocs(
    [
      placeRow({
        name: "Brooklyn Bagel",
        street: "COURT ST",
        houseNumber: parseHouseNumber("312"),
        ...BROOKLYN,
      }),
      placeRow({
        name: "Queens Bagel",
        street: "COURT ST",
        houseNumber: parseHouseNumber("312"),
        ...QUEENS,
      }),
    ],
    addresses,
  );
  const brooklyn = docs.find((doc) => doc.name === "Brooklyn Bagel");
  const queens = docs.find((doc) => doc.name === "Queens Bagel");
  // The places blob is ascending, so Brooklyn is 0 and Queens is 1.
  expect(brooklyn?.placeIndex).toBe(0);
  expect(queens?.placeIndex).toBe(1);
  expect(brooklyn?.streetIndex).not.toBe(queens?.streetIndex);
});

test("a place that never joined carries no street, and no borough where nothing places it", () => {
  const addresses = addressFile([
    address("COURT ST", "Brooklyn", "312", BROOKLYN),
  ]);
  const { docs, summary } = buildDocs(
    [placeRow({ name: "Prospect Park" })],
    addresses,
  );
  const park = docs.find((doc) => doc.name === "Prospect Park");
  expect(park?.placeIndex).toBe(-1);
  expect(park?.streetIndex).toBe(-1);
  expect(park?.number).toBeNull();
  expect(summary.joined).toBe(0);
  expect(summary.homeless).toBe(1);
});

// An Overture row with no address says nothing of its borough.
test("a place with no address takes its borough from the boundary it is inside", () => {
  const addresses = addressFile([
    address("COURT ST", "Brooklyn", "312", BROOKLYN),
    address("MAIN ST", "Queens", "40", QUEENS),
  ]);
  const areas: PlaceArea[] = [
    { placeIndex: 0, contains: ({ lng }) => lng < -73.9 },
    { placeIndex: 1, contains: ({ lng }) => lng >= -73.9 },
  ];
  const { docs, summary } = buildDocs(
    [
      placeRow({ name: "Prospect Park" }),
      placeRow({ name: "Flushing Meadows", ...QUEENS }),
      // The street's borough still wins where there is one.
      placeRow({
        name: "Brooklyn Bagel",
        street: "COURT ST",
        houseNumber: parseHouseNumber("312"),
      }),
    ],
    addresses,
    { areas },
  );
  const borough = (name: string) =>
    docs.find((doc) => doc.name === name)?.placeIndex;
  expect(borough("Prospect Park")).toBe(0);
  expect(borough("Flushing Meadows")).toBe(1);
  expect(borough("Brooklyn Bagel")).toBe(0);
  expect(summary.bounded).toBe(2);
  expect(summary.homeless).toBe(0);
});

// The Manhattan line is Brooklyn's old shoreline, so a pier built past it is a part of Manhattan.
test("a boundary part with none of its borough's addresses takes the nearest address's borough", () => {
  const addresses = addressFile([
    address("FURMAN ST", "Brooklyn", "334", { lat: 40.6935, lng: -73.9995 }),
    address("SOUTH ST", "Manhattan", "89", { lat: 40.7055, lng: -74.0025 }),
  ]);
  const areas: PlaceArea[] = [
    { placeIndex: 1, contains: ({ lat }) => lat > 40.7 },
    { placeIndex: 1, contains: ({ lat, lng }) => lat <= 40.7 && lng < -74 },
    { placeIndex: 0, contains: ({ lat, lng }) => lat <= 40.7 && lng >= -74 },
  ];
  const { docs } = buildDocs(
    [
      placeRow({ name: "Pier 6", lat: 40.6931, lng: -74.0015 }),
      // Liberty Island: the same part, and no address within reach of it.
      placeRow({ name: "Crown Cafe", lat: 40.6898, lng: -74.0451 }),
    ],
    addresses,
    {
      areas,
      sets: [
        {
          kind: "art",
          source: "art",
          prominence: 150,
          priority: 0,
          points: [{ name: "Turning Stone", lat: 40.6932, lng: -74.0012 }],
        },
      ],
    },
  );
  const borough = (name: string) =>
    docs.find((doc) => doc.name === name)?.placeIndex;
  expect(borough("Pier 6")).toBe(0);
  expect(borough("Turning Stone")).toBe(0);
  expect(borough("Crown Cafe")).toBe(1);
});

// Randall's Island is Manhattan with the Bronx's houses nearer its north shore than its own.
test("a boundary part with its borough's addresses on it keeps its borough", () => {
  const addresses = addressFile([
    address("E 132 ST", "Bronx", "700", { lat: 40.8, lng: -73.915 }),
    address("RANDALLS ISLAND", "Manhattan", "20", { lat: 40.79, lng: -73.92 }),
  ]);
  const areas: PlaceArea[] = [
    { placeIndex: 1, contains: ({ lat }) => lat < 40.799 },
    { placeIndex: 0, contains: ({ lat }) => lat >= 40.799 },
  ];
  const { docs } = buildDocs(
    [placeRow({ name: "Field 41", lat: 40.7985, lng: -73.915 })],
    addresses,
    { areas },
  );
  expect(docs.find((doc) => doc.name === "Field 41")?.placeIndex).toBe(1);
});

test("a street is one document per (name, place), placed among its own addresses", () => {
  const addresses = addressFile([
    address("COURT ST", "Brooklyn", "312", BROOKLYN),
    address("COURT ST", "Queens", "312", QUEENS),
  ]);
  const { docs, summary } = buildDocs([], addresses);
  expect(summary.streets).toBe(2);
  expect(docs.map((doc) => doc.kind)).toEqual(["street", "street"]);
  expect(docs[0].lat).toBeCloseTo(BROOKLYN.lat, 4);
  expect(docs[1].lat).toBeCloseTo(QUEENS.lat, 4);
});

test("a numbered street is indexed in every spelling it gets typed as", () => {
  const tokens = streetTokens("W 5 ST", "West 5th Street");
  expect(tokens).toContain("5");
  expect(tokens).toContain("5th");
  expect(tokens).toContain("fifth");
  expect(tokens).toContain("west");
  expect(tokens).toContain("st");
  expect(tokens).toContain("street");
  const high = streetTokens("W 271 ST", "West 271st Street");
  expect(high).toContain("two");
  expect(high).toContain("hundred");
  expect(high).toContain("seventy");
  expect(high).toContain("first");
  // A graph-named street has only the suffixed spelling, so a suffix must spell out too.
  expect(streetTokens("West 4th Street", "West 4th Street")).toContain(
    "fourth",
  );
});

test("the numbered street a query spells out is the one that comes back", () => {
  const addresses = addressFile([
    address("5 AVE", "Manhattan", "350", { lat: 40.748, lng: -73.985 }),
    address("6 AVE", "Manhattan", "350", { lat: 40.748, lng: -73.988 }),
  ]);
  const { docs } = buildDocs([], addresses);
  const index = decodeSearchIndex(encodeSearch(docs).bytes);
  const found = (text: string) =>
    searchNames(index, {
      text,
      center: { lat: 40.748, lng: -73.986 },
      limit: 5,
    }).map((hit) => hit.name);
  expect(found("fifth avenue")[0]).toBe("5th Avenue");
  expect(found("5 ave")[0]).toBe("5th Avenue");
  expect(found("5th ave")[0]).toBe("5th Avenue");
});

test("the categories that matter outrank the ones that do not", () => {
  expect(prominenceOf("metro_station", false)).toBeGreaterThan(
    prominenceOf("park", false),
  );
  expect(prominenceOf("park", false)).toBeGreaterThan(
    prominenceOf("art_museum", false),
  );
  expect(prominenceOf("art_museum", false)).toBeGreaterThan(
    prominenceOf("high_school", false),
  );
  expect(prominenceOf("high_school", false)).toBeGreaterThan(
    prominenceOf("pizza_restaurant", false),
  );
  expect(prominenceOf("pizza_restaurant", false)).toBeGreaterThan(
    prominenceOf("health_care", false),
  );
  expect(prominenceOf("health_care", false)).toBeGreaterThan(
    prominenceOf("professional_service", false),
  );
  expect(prominenceOf(null, false)).toBe(prominenceOf("health_care", false));
});

test("a category is read as words, not as a substring of one", () => {
  expect(prominenceOf("gas_station", false)).toBeLessThan(
    prominenceOf("train_station", false),
  );
  expect(prominenceOf("parking", false)).toBeLessThan(
    prominenceOf("park", false),
  );
  expect(prominenceOf("marketing_agency", false)).toBeLessThan(
    prominenceOf("grocery_store", false),
  );
  expect(prominenceOf("historic_site", false)).toBe(prominenceOf(null, false));
});

test("a slug the taxonomy renamed keeps the tier its old name had", () => {
  const civic = prominenceOf("high_school", false);
  expect(prominenceOf("christian_place_of_worship", false)).toBe(civic);
  expect(prominenceOf("jewish_place_of_worship", false)).toBe(civic);
  expect(prominenceOf("fire_station", false)).toBe(civic);
  expect(prominenceOf("police_station", false)).toBe(civic);
  const stage = prominenceOf("playground", false);
  expect(prominenceOf("theatre_venue", false)).toBe(stage);
  expect(prominenceOf("performing_arts_venue", false)).toBe(stage);
  expect(prominenceOf("mountain_bike_trail", false)).toBe(stage);
  const transit = prominenceOf("train_station", false);
  expect(prominenceOf("public_transit_facility_or_service", false)).toBe(
    transit,
  );
  expect(prominenceOf("light_rail_and_subway_station", false)).toBe(transit);
  expect(prominenceOf("heliport", false)).toBe(transit);
  expect(prominenceOf("community_garden", false)).toBe(
    prominenceOf("park", false),
  );
  const office = prominenceOf("professional_service", false);
  expect(prominenceOf("attorney_or_law_firm", false)).toBe(office);
  expect(prominenceOf("corporate_or_business_office", false)).toBe(office);
  expect(prominenceOf("warehouse_club_store", false)).toBe(office);
  // A plain warehouse was never an office.
  expect(prominenceOf("warehouse", false)).toBe(prominenceOf(null, false));
  expect(prominenceOf("spa", false)).toBe(prominenceOf("hotel", false));
});

test("a park with a house number on it is a business", () => {
  // Overture files a Meeker Avenue storefront under `park`; a museum has a front door either way.
  expect(prominenceOf("park", true)).toBe(prominenceOf(null, false));
  expect(prominenceOf("park", true)).toBeLessThan(prominenceOf("park", false));
  expect(prominenceOf("art_museum", true)).toBe(
    prominenceOf("art_museum", false),
  );
});

test("the summary counts the names nothing will ever find", () => {
  const addresses = addressFile([
    address("COURT ST", "Brooklyn", "312", BROOKLYN),
  ]);
  const { summary } = buildDocs(
    [
      placeRow({ name: "!!!" }),
      placeRow({ name: "Joes Pizza" }),
      placeRow({
        name: Array.from({ length: 20 }, (_, at) => `word${at}`).join(" "),
      }),
    ],
    addresses,
  );
  expect(summary.places).toBe(3);
  expect(summary.untokenized).toBe(1);
  expect(summary.longNames).toBe(1);
});

test("the encoder reports the corpus it wrote", () => {
  const addresses = addressFile([
    address("COURT ST", "Brooklyn", "312", BROOKLYN),
  ]);
  const { docs } = buildDocs(
    [
      placeRow({ name: "Joes Pizza", category: "pizza_restaurant" }),
      placeRow({ name: "Pizza Palace", category: "pizza_restaurant" }),
      placeRow({ name: "Bagel Shop", category: "bakery" }),
    ],
    addresses,
  );
  const encoded = encodeSearch(docs);
  expect(encoded.docCount).toBe(4);
  expect(encoded.largestList).toEqual({ token: "pizza", postings: 2 });
  expect(encoded.postingBytes).toBeGreaterThan(0);
  expect(encoded.bytes.byteLength).toBeLessThan(
    encoded.bytes.buffer.byteLength,
  );
});

test("a named point is a document of its own kind", () => {
  const addresses = addressFile([
    address("COURT ST", "Brooklyn", "312", BROOKLYN),
  ]);
  const { docs, summary } = buildDocs([], addresses, {
    sets: [
      {
        kind: "station",
        source: "subway",
        prominence: 240,
        priority: 0,
        points: [
          { name: "Borough Hall", detail: "2/3/4/5/R", ...BROOKLYN },
          { name: "!!!", ...BROOKLYN },
        ],
      },
    ],
  });
  const station = docs.find((doc) => doc.name === "Borough Hall");
  expect(station?.kind).toBe("station");
  expect(station?.prominence).toBe(240);
  // The routes ride in the category slot.
  expect(station?.category).toBe("2/3/4/5/R");
  expect(summary.points).toBe(1);
});

test("one place two sources name is one document, and the curated one is what stays", () => {
  const addresses = addressFile([
    address("COURT ST", "Brooklyn", "312", BROOKLYN),
  ]);
  const nearby = { lat: BROOKLYN.lat + 0.0005, lng: BROOKLYN.lng };
  const { docs, summary } = buildDocs(
    [
      placeRow({
        name: "Borough Hall",
        category: "historic_site",
        street: "COURT ST",
        houseNumber: parseHouseNumber("312"),
      }),
      placeRow({ name: "Borough Hall", ...QUEENS }),
    ],
    addresses,
    {
      sets: [
        {
          kind: "station",
          source: "subway",
          prominence: 240,
          priority: 0,
          points: [{ name: "Borough Hall", detail: "2/3/4/5/R", ...nearby }],
        },
      ],
    },
  );
  const kept = docs.filter((doc) => doc.name === "Borough Hall");
  expect(kept.map((doc) => doc.kind)).toEqual(["place", "station"]);
  expect(summary.duplicates).toBe(1);
  // The station takes the dropped row's door and borough, but keeps its own routes.
  const station = kept.find((doc) => doc.kind === "station");
  expect(station?.number).toEqual(parseHouseNumber("312"));
  expect(station?.placeIndex).toBe(0);
  expect(station?.category).toBe("2/3/4/5/R");
  expect(docs.some((doc) => doc.lat === QUEENS.lat)).toBe(true);
});

test("a dining point behind an Overture row of the same name is the one that goes", () => {
  const addresses = addressFile([
    address("COURT ST", "Brooklyn", "312", BROOKLYN),
  ]);
  const { docs } = buildDocs(
    [placeRow({ name: "Killmeyer's", category: "bar" })],
    addresses,
    {
      sets: [
        {
          kind: "place",
          source: "dining",
          prominence: 120,
          priority: 2,
          points: [{ name: "Killmeyer's", ...BROOKLYN }],
        },
      ],
    },
  );
  const kept = docs.filter((doc) => doc.name === "Killmeyer's");
  expect(kept).toHaveLength(1);
  expect(kept[0].category).toBe("bar");
});

test("a district takes the borough of the shop on its corner and not the shop's door", () => {
  const addresses = addressFile([
    address("COURT ST", "Brooklyn", "312", BROOKLYN),
  ]);
  const nearby = { lat: BROOKLYN.lat + 0.0005, lng: BROOKLYN.lng };
  const { docs } = buildDocs(
    [
      placeRow({
        name: "Bay Ridge",
        category: "banks",
        street: "COURT ST",
        houseNumber: parseHouseNumber("312"),
      }),
    ],
    addresses,
    {
      sets: [
        {
          kind: "neighborhood",
          source: "neighborhoods",
          prominence: 150,
          priority: 0,
          points: [{ name: "Bay Ridge", ...nearby }],
        },
      ],
    },
  );
  const kept = docs.filter((doc) => doc.name === "Bay Ridge");
  expect(kept.map((doc) => doc.kind)).toEqual(["neighborhood"]);
  expect(kept[0].placeIndex).toBe(0);
  expect(kept[0].category).toBe(null);
  expect(kept[0].streetIndex).toBe(-1);
  expect(kept[0].number).toBe(null);
});

test("the higher of two sources' tiers is what the one document keeps", () => {
  const addresses = addressFile([
    address("COURT ST", "Brooklyn", "312", BROOKLYN),
  ]);
  const nearby = { lat: BROOKLYN.lat + 0.0005, lng: BROOKLYN.lng };
  const { docs } = buildDocs(
    [placeRow({ name: "Nolan Park", category: "park" })],
    addresses,
    {
      sets: [
        {
          kind: "neighborhood",
          source: "neighborhoods",
          prominence: 150,
          priority: 0,
          points: [{ name: "Nolan Park", ...nearby }],
        },
      ],
    },
  );
  const kept = docs.filter((doc) => doc.name === "Nolan Park");
  expect(kept.map((doc) => doc.kind)).toEqual(["neighborhood"]);
  expect(kept[0].prominence).toBe(prominenceOf("park", false));
});

test("a street the graph names and the address file does not is still a document", () => {
  const addresses = addressFile([
    address("COURT ST", "Brooklyn", "312", BROOKLYN),
  ]);
  const { docs, summary } = buildDocs([], addresses, {
    streets: [{ name: "Bow Bridge", tokens: ["bow", "bridge"], ...BROOKLYN }],
  });
  const bridge = docs.find((doc) => doc.name === "Bow Bridge");
  expect(bridge?.kind).toBe("street");
  expect(bridge?.streetIndex).toBe(-1);
  expect(summary.graphStreets).toBe(1);
});

test("a document's token count is the words of its name, however often one repeats", () => {
  const addresses = addressFile([
    address("COURT ST", "Brooklyn", "312", BROOKLYN),
  ]);
  const { docs } = buildDocs(
    [placeRow({ name: "Boutique Boutique" }), placeRow({ name: "Boutique" })],
    addresses,
  );
  const index = decodeSearchIndex(encodeSearch(docs).bytes);
  const doc = docs.findIndex(({ name }) => name === "Boutique Boutique");
  expect(unpackTokenInfo(index.tokenInfo[doc]).tokenCount).toBe(2);
  // So one typed word covers half of "Boutique Boutique" but all of "Boutique".
  const found = searchNames(index, {
    text: "boutique",
    center: BROOKLYN,
    limit: 5,
  });
  const textOf = (name: string): number =>
    found.find((hit) => hit.name === name)?.text ?? Number.NaN;
  expect(textOf("Boutique Boutique")).toBeLessThan(textOf("Boutique"));
});

test("a place past the fifteenth round-trips", () => {
  const rows: AddressRow[] = Array.from({ length: 20 }, (_, place) =>
    address("MAIN ST", `Town ${String(place).padStart(2, "0")}`, "1", BROOKLYN),
  );
  const addresses = addressFile(rows);
  const { docs } = buildDocs([], addresses);
  const index = decodeSearchIndex(encodeSearch(docs).bytes);
  const places = [...index.tokenInfo].map(
    (info) => unpackTokenInfo(info).placeIndex,
  );
  expect(Math.max(...places)).toBe(19);
});

test("the surest of a park filed twice leads, and the rest drop a tier but stay", () => {
  const listing = (
    confidence: number,
    northMeters: number,
    name = "Missouri Botanical Garden",
    category = "botanical_garden",
  ) =>
    placeRow({
      name,
      category,
      lat: BROOKLYN.lat + northMeters / 111_320,
      confidence,
    });
  const { docs, summary } = buildDocs(
    [
      listing(0.69, 0),
      listing(0.99, 633),
      // A name filed far apart is many places, so the nearest still leads.
      listing(0.9, 0, "Dog Run", "dog_park"),
      listing(0.7, 300, "Dog Run", "dog_park"),
      listing(0.7, 3000, "Dog Run", "dog_park"),
      listing(0.9, 0, "Playground"),
      listing(0.7, 100, "Playground"),
    ],
    addressFile([]),
  );
  expect(docs.map((doc) => doc.prominence)).toEqual([
    195, 235, 195, 195, 195, 235, 235,
  ]);
  expect(summary.repeatedAreas).toBe(1);
});

test("a ferry route is no street, though its edge has a drawn shape", () => {
  const nodes = [0, 0.01, 0.02].map((lng) => ({ lat: 0, lng }));
  const walk = { ferry: false, cover: 0, durationSeconds: 0 };
  const graph = {
    ...buildGraph(nodes, [
      { a: 0, b: 1, ...walk },
      { a: 1, b: 2, ferry: true, cover: 0, durationSeconds: 600 },
      { a: 1, b: 2, ...walk },
    ]),
    names: ["PIER ST", "Astoria", "COURT ST"],
    edgeNameId: Uint16Array.of(0, 1, 2),
    edgeGeomCount: Uint16Array.of(0, 5, 0),
  };
  const streets = namedStreets(graph, new Set(["COURT ST"]));
  expect(streets.map(({ name }) => name)).toEqual(["Pier Street"]);
});
