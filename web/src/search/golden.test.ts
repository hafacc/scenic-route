// Ranking checked against a real index, where a weight moved a tenth changes everything.

import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { gunzipSync } from "node:zlib";
import manifest from "../tree-cover/manifest.json";
import { type AddressIndex, decodeAddresses } from "./addresses";
import { reverseCity } from "./reverse";
import { type DocKind, tokenize } from "./search-format";
import {
  decodeSearchIndex,
  type SearchIndex,
  searchCity,
} from "./search-query";

interface Point {
  lat: number;
  lng: number;
}

interface City {
  index: SearchIndex;
  addresses: AddressIndex;
  center: Point;
}

// The kept index, or the one under PUBLIC: the monthly job tests what it just built.
const DATA_DIR =
  process.env.PUBLIC ??
  join(import.meta.dirname, "../../../shared/fixtures/search/sources");

function artifact(name: string): Uint8Array {
  return new Uint8Array(gunzipSync(readFileSync(join(DATA_DIR, name))));
}

// Derived the way src/cities.ts derives it, so a bounds change moves both together.
function load(cityId: string): City {
  const bounds = manifest.cities.find(({ id }) => id === cityId)?.bounds;
  if (bounds === undefined) {
    throw new Error(`no city ${cityId} in the manifest`);
  }
  return {
    index: decodeSearchIndex(artifact(`search/${cityId}.bin.gz`)),
    addresses: decodeAddresses(artifact(`addresses/${cityId}.bin.gz`)),
    center: {
      lat: (bounds.north + bounds.south) / 2,
      lng: (bounds.east + bounds.west) / 2,
    },
  };
}

const nyc = load("nyc");
const sf = load("sf");
const stl = load("stl");
const phl = load("phl");

function metersApart(left: Point, right: Point): number {
  const north = (left.lat - right.lat) * 111_320;
  const east =
    (left.lng - right.lng) * 111_320 * Math.cos((left.lat * Math.PI) / 180);
  return Math.hypot(north, east);
}

// Part of the case: half of these answers move with the map center.
const BRYANT_PARK: Point = { lat: 40.7536, lng: -73.9832 };
const UNION_SQUARE: Point = { lat: 40.73, lng: -73.99 };
const UPPER_EAST_SIDE: Point = { lat: 40.773, lng: -73.963 };
const DUMBO: Point = { lat: 40.7033, lng: -73.9938 };
const MISSION: Point = { lat: 37.7599, lng: -122.4148 };
const CENTRAL_WEST_END: Point = { lat: 38.6424, lng: -90.258 };
const KIRKWOOD: Point = { lat: 38.581, lng: -90.407 };
const PHL_CITY_HALL: Point = { lat: 39.9526, lng: -75.1652 };
const OLD_CITY: Point = { lat: 39.95, lng: -75.148 };

// MAX_LOCAL_RESULTS in src/geocode.ts; the correction pass only runs below it, so it changes answers.
const ASKED = 8;

interface Golden {
  query: string;
  from: Point;
  // Spelled as the artifact spells it; a pattern where a month's data may move between right names.
  name: string | RegExp;
  // A street is one point for its whole length, so its tolerance is loose.
  at: Point;
  within: number;
  kind: DocKind | readonly DocKind[];
  exact?: boolean;
  why: string;
}

const NYC_GOLDEN: readonly Golden[] = [
  {
    query: "5 Av",
    from: UPPER_EAST_SIDE,
    name: "5th Avenue",
    at: { lat: 40.77037, lng: -73.96849 },
    within: 1500,
    kind: "street",
    why: "the avenue, not the station of the same name and not 57th Avenue",
  },
  {
    query: "5 Av",
    from: UNION_SQUARE,
    name: "5th Avenue",
    at: { lat: 40.77037, lng: -73.96849 },
    within: 6000,
    kind: "street",
    why: "the avenue, not the doorway numbered 5 on Avenue A a few blocks east",
  },
  {
    query: "shake sh",
    from: BRYANT_PARK,
    name: "Shake Shack",
    at: { lat: 40.75486, lng: -73.98534 },
    within: 400,
    kind: "place",
    why: "the chain, not Shake Top DeLite, and the branch you are standing by",
  },
  {
    query: "shake shak",
    from: BRYANT_PARK,
    name: "Shake Shack",
    at: { lat: 40.75486, lng: -73.98534 },
    within: 400,
    kind: "place",
    why: "one letter short of the name still finds it",
  },
  {
    query: "Prospect Park",
    from: nyc.center,
    name: "Prospect Park",
    at: { lat: 40.6602, lng: -73.96895 },
    within: 2000,
    kind: "place",
    why: "the park, not the storefront on Meeker Avenue that is filed as one",
  },
  {
    query: "prosepct park",
    from: nyc.center,
    name: "Prospect Park",
    at: { lat: 40.6602, lng: -73.96895 },
    within: 2000,
    kind: "place",
    why: "two letters swapped still finds the park",
  },
  {
    query: "Williamsburg",
    from: nyc.center,
    name: "Williamsburg",
    at: { lat: 40.71462, lng: -73.95345 },
    within: 1000,
    kind: "neighborhood",
    why: "the neighborhood, which is the hole that made a network geocoder look necessary",
  },
  {
    query: "312 Court St",
    from: nyc.center,
    name: "312 Court Street",
    at: { lat: 40.68351, lng: -73.99551 },
    within: 150,
    kind: "street",
    exact: true,
    why: "the door, out of the address file, and the number the file holds",
  },
  {
    query: "312 corut st",
    from: nyc.center,
    name: "312 Court Street",
    at: { lat: 40.68351, lng: -73.99551 },
    within: 150,
    kind: "street",
    exact: true,
    why: "a street spelled wrongly still opens its doors",
  },
  {
    query: "Katz's Delicatessen E Houston St",
    from: nyc.center,
    name: "Katz's Delicatessen",
    at: { lat: 40.72227, lng: -73.98741 },
    within: 150,
    kind: "place",
    why: "the street a place sits on answers for it, though its name never says so",
  },
  {
    query: "bryant park",
    from: BRYANT_PARK,
    name: "Bryant Park",
    at: { lat: 40.7536, lng: -73.9832 },
    within: 400,
    kind: "street",
    why: "the park underfoot, not Bryant Park 42street in Brooklyn",
  },
  {
    query: "katzs delicatesen e houston st",
    from: nyc.center,
    name: "Katz's Delicatessen",
    at: { lat: 40.72227, lng: -73.98741 },
    within: 150,
    kind: "place",
    why: "and it survives the apostrophe dropped and the letter missed on the way",
  },
  {
    query: "Peter Luger",
    from: nyc.center,
    name: "Peter Luger Steak House",
    at: { lat: 40.70984, lng: -73.96256 },
    within: 150,
    kind: "place",
    why: "half a name beats every St Peter in Brooklyn",
  },
  {
    query: "peter lugar",
    from: nyc.center,
    name: "Peter Luger Steak House",
    at: { lat: 40.70984, lng: -73.96256 },
    within: 150,
    kind: "place",
    why: "and so does half a name spelled as it sounds",
  },
  {
    query: "fifth avenue",
    from: UNION_SQUARE,
    name: "5th Avenue",
    at: { lat: 40.77037, lng: -73.96849 },
    within: 6000,
    kind: "street",
    why: "the avenue is indexed under the word it is spoken with, not only its digits",
  },
  {
    query: "fifth ave",
    from: UNION_SQUARE,
    name: "5th Avenue",
    at: { lat: 40.77037, lng: -73.96849 },
    within: 6000,
    kind: "street",
    why: "and the spelled-out name answers before it is finished",
  },
  {
    query: "Metropolitan Museum of Art",
    from: nyc.center,
    name: /^(The )?Metropolitan Museum of Art$/,
    at: { lat: 40.77944, lng: -73.96324 },
    within: 300,
    kind: ["place", "landmark"],
    why: "the museum, not a pin in Queens that borrows its name",
  },
  {
    query: "Metropolitan Museum of Art",
    from: UPPER_EAST_SIDE,
    name: /^(The )?Metropolitan Museum of Art$/,
    at: { lat: 40.77944, lng: -73.96324 },
    within: 300,
    kind: ["place", "landmark"],
    why: "and not one on York Avenue, though that is nearer",
  },
  {
    query: "The Metropolitan Museum of Art",
    from: BRYANT_PARK,
    name: /^(The )?Metropolitan Museum of Art$/,
    at: { lat: 40.77944, lng: -73.96324 },
    within: 300,
    kind: ["place", "landmark"],
    why: "nor its store at Macy's, a few blocks off",
  },
  {
    query: "Museum of Modern Art",
    from: nyc.center,
    name: /^(The )?Museum of Modern Art\b/,
    at: { lat: 40.76135, lng: -73.97768 },
    within: 250,
    kind: ["place", "landmark"],
    why: "the museum, not one Overture files in Brooklyn",
  },
  {
    query: "Museum of Modern Art",
    from: BRYANT_PARK,
    name: /^(The )?Museum of Modern Art\b/,
    at: { lat: 40.76135, lng: -73.97768 },
    within: 250,
    kind: ["place", "landmark"],
    why: "and not the pin on Seventh Avenue on the way there",
  },
  {
    query: "New York Botanical Garden",
    from: nyc.center,
    name: /^(The )?New York Botanical Garden$/,
    at: { lat: 40.8645, lng: -73.8785 },
    within: 1000,
    kind: ["place", "landmark"],
    why: "the garden in the Bronx, not a pin in Rockaway",
  },
  {
    query: "New York Botanical Garden",
    from: BRYANT_PARK,
    name: /^(The )?New York Botanical Garden$/,
    at: { lat: 40.8645, lng: -73.8785 },
    within: 1000,
    kind: ["place", "landmark"],
    why: "and not its classroom on 44th Street",
  },
  {
    query: "Bronx Zoo",
    from: nyc.center,
    name: /^(The )?Bronx Zoo$/,
    at: { lat: 40.8506, lng: -73.877 },
    within: 1000,
    kind: ["place", "landmark"],
    why: "the zoo, whose own listing opens with a The nobody types",
  },
];

const SF_GOLDEN: readonly Golden[] = [
  {
    query: "Ferry Building",
    from: sf.center,
    name: "Ferry Building",
    at: { lat: 37.79576, lng: -122.39352 },
    within: 200,
    kind: "landmark",
    why: "the landmark, not the four shops and the stop named after it",
  },
  {
    query: "992 Valencia St",
    from: MISSION,
    name: "992 Valencia Street",
    at: { lat: 37.75704, lng: -122.42143 },
    within: 150,
    kind: "street",
    exact: true,
    why: "the address file answers the other city too",
  },
  {
    query: "tartine bakery",
    from: MISSION,
    name: "Tartine Bakery",
    at: { lat: 37.76143, lng: -122.42409 },
    within: 150,
    kind: "place",
    why: "the bakery, not the manufactory, the bar or the holding company",
  },
  {
    query: "tartine bakry",
    from: MISSION,
    name: "Tartine Bakery",
    at: { lat: 37.76143, lng: -122.42409 },
    within: 150,
    kind: "place",
    why: "and it survives a missing letter",
  },
];

const STL_GOLDEN: readonly Golden[] = [
  {
    query: "Forest Park",
    from: CENTRAL_WEST_END,
    name: "Forest Park",
    // Overture has the park twice, both inside it; which leads moves with the map center.
    at: { lat: 38.637, lng: -90.285 },
    within: 2000,
    kind: "place",
    why: "the park, not Forest Park Avenue or Forest Park Southeast",
  },
  {
    query: "Missouri Botanical Garden",
    from: CENTRAL_WEST_END,
    name: "Missouri Botanical Garden",
    at: { lat: 38.6156, lng: -90.2581 },
    within: 300,
    kind: "place",
    why: "the garden itself, not one of its pavilions",
  },
  {
    query: "Union Station",
    from: CENTRAL_WEST_END,
    name: "Union Station",
    at: { lat: 38.6266, lng: -90.2065 },
    within: 300,
    kind: "station",
    why: "the MetroLink stop, which leads the Amtrak station across the tracks",
  },
  {
    query: "Forest Park DeBaliviere",
    from: CENTRAL_WEST_END,
    name: "Forest Park DeBaliviere",
    at: { lat: 38.6478, lng: -90.2846 },
    within: 300,
    kind: "station",
    why: "a MetroLink station by its full name",
  },
  {
    query: "4651 Maryland Ave",
    from: CENTRAL_WEST_END,
    name: "4651 Maryland Avenue",
    at: { lat: 38.645, lng: -90.261 },
    within: 100,
    kind: "street",
    exact: true,
    why: "a city door, found through the parcel points",
  },
  {
    query: "7700 Forsyth Blvd",
    from: CENTRAL_WEST_END,
    name: "7700 Forsyth Boulevard",
    at: { lat: 38.6497, lng: -90.3343 },
    within: 100,
    kind: "street",
    exact: true,
    why: "a Clayton door, found through the county's address points",
  },
  {
    query: "Amtrak",
    from: CENTRAL_WEST_END,
    name: /\b(Amtrak|Gateway)\b/i,
    at: { lat: 38.6243, lng: -90.2036 },
    within: 300,
    kind: "place",
    why: "the main station downtown, not the stop in Kirkwood called only Amtrak",
  },
  {
    query: "Amtrak",
    from: KIRKWOOD,
    name: "Amtrak",
    at: { lat: 38.58095, lng: -90.40674 },
    within: 300,
    kind: "place",
    why: "but the Kirkwood stop to somebody standing in Kirkwood",
  },
  {
    query: "St. Louis Zoo",
    from: stl.center,
    name: /^(Saint|St\.?) Louis Zoo$/,
    at: { lat: 38.635, lng: -90.2909 },
    within: 800,
    kind: ["place", "landmark"],
    why: "the zoo, however its Saint is spelled",
  },
];

const PHL_GOLDEN: readonly Golden[] = [
  {
    query: "30th Street Station",
    from: phl.center,
    name: /\b30th Street Station$/,
    at: { lat: 39.9557, lng: -75.1819 },
    within: 250,
    kind: ["place", "station"],
    why: "the station, not the coach stop beside it",
  },
  {
    query: "30th Street Station",
    from: PHL_CITY_HALL,
    name: /\b30th Street Station$/,
    at: { lat: 39.9557, lng: -75.1819 },
    within: 250,
    kind: ["place", "station"],
    why: "and not the plaza out front",
  },
  {
    query: "Reading Terminal Market",
    from: phl.center,
    name: "Reading Terminal Market",
    at: { lat: 39.95318, lng: -75.15931 },
    within: 200,
    kind: ["place", "landmark"],
    why: "the market, not a stall in it",
  },
  {
    query: "reading terminl market",
    from: phl.center,
    name: "Reading Terminal Market",
    at: { lat: 39.95318, lng: -75.15931 },
    within: 200,
    kind: ["place", "landmark"],
    why: "and it survives a missing letter",
  },
  {
    query: "Liberty Bell",
    from: OLD_CITY,
    name: "Liberty Bell",
    at: { lat: 39.94962, lng: -75.15029 },
    within: 200,
    kind: ["place", "landmark"],
    why: "the bell, not the food market or the law firm",
  },
  {
    query: "Rittenhouse Square",
    from: PHL_CITY_HALL,
    name: "Rittenhouse Square",
    at: { lat: 39.9494, lng: -75.1718 },
    within: 400,
    kind: ["neighborhood", "landmark", "street"],
    why: "the square and the neighborhood around it",
  },
  {
    query: "University of Pennsylvania",
    from: phl.center,
    name: "University of Pennsylvania",
    at: { lat: 39.9522, lng: -75.1932 },
    within: 900,
    kind: "place",
    why: "the campus, not its museum or its hospital",
  },
  {
    query: "Philadelphia Museum of Art",
    from: phl.center,
    name: "Philadelphia Museum of Art",
    at: { lat: 39.9656, lng: -75.181 },
    within: 300,
    kind: ["place", "landmark"],
    why: "the museum, not its offices",
  },
  {
    query: "Franklin Institute",
    from: PHL_CITY_HALL,
    name: /^(The )?Franklin Institute$/,
    at: { lat: 39.9582, lng: -75.1732 },
    within: 200,
    kind: ["place", "landmark"],
    why: "the science museum, not the old building on Seventh Street",
  },
  {
    query: "Lincoln Financial Field",
    from: phl.center,
    name: "Lincoln Financial Field",
    at: { lat: 39.9008, lng: -75.1675 },
    within: 400,
    kind: "place",
    why: "the stadium, not the pin on South Broad Street",
  },
  {
    query: "Adventure Aquarium",
    from: PHL_CITY_HALL,
    name: "Adventure Aquarium",
    at: { lat: 39.9446, lng: -75.1312 },
    within: 300,
    kind: "place",
    why: "across the river in Camden",
  },
  {
    query: "69th Street Transit Center",
    from: phl.center,
    name: "69th Street Transit Center",
    at: { lat: 39.96227, lng: -75.25876 },
    within: 300,
    kind: "station",
    why: "the terminal in Upper Darby",
  },
  {
    query: "1234 Market St",
    from: phl.center,
    name: "1234 Market Street",
    at: { lat: 39.9517, lng: -75.161 },
    within: 150,
    kind: "street",
    exact: true,
    why: "a city door",
  },
  {
    query: "401 Market St Camden",
    from: phl.center,
    name: "401 Market Street",
    at: { lat: 39.9462, lng: -75.1219 },
    within: 150,
    kind: "street",
    exact: true,
    why: "and the Camden door of a street both cities have",
  },
];

function check(city: City, golden: Golden): void {
  const { query, from, name, at, within, kind, exact, why } = golden;
  const [top] = searchCity(city.index, city.addresses, {
    text: query,
    center: from,
    limit: ASKED,
  });
  expect(top, `"${query}" answered nothing — ${why}`).toBeDefined();
  const said = `"${query}" led with ${top.kind} "${top.name}" at ${top.lat.toFixed(5)},${top.lng.toFixed(5)} — ${why}`;
  expect(top.name, said).toMatch(
    typeof name === "string" ? new RegExp(`^${RegExp.escape(name)}$`) : name,
  );
  expect([kind].flat(), said).toContain(top.kind);
  expect(metersApart(top, at), said).toBeLessThanOrEqual(within);
  expect(top.exact, said).toBe(exact ?? null);
}

for (const golden of NYC_GOLDEN) {
  test(`nyc: "${golden.query}" — ${golden.why}`, () => {
    check(nyc, golden);
  });
}

for (const golden of SF_GOLDEN) {
  test(`sf: "${golden.query}" — ${golden.why}`, () => {
    check(sf, golden);
  });
}

for (const golden of STL_GOLDEN) {
  test(`stl: "${golden.query}" — ${golden.why}`, () => {
    check(stl, golden);
  });
}

for (const golden of PHL_GOLDEN) {
  test(`phl: "${golden.query}" — ${golden.why}`, () => {
    check(phl, golden);
  });
}

test("the map center picks the branch, not the city", () => {
  const branch = (from: Point): Point => {
    const [top] = searchCity(nyc.index, nyc.addresses, {
      text: "shake sh",
      center: from,
      limit: ASKED,
    });
    expect(top.name).toBe("Shake Shack");
    return top;
  };
  // The map center is the search's only spatial input.
  expect(metersApart(branch(BRYANT_PARK), BRYANT_PARK)).toBeLessThan(500);
  expect(metersApart(branch(DUMBO), DUMBO)).toBeLessThan(500);
});

test("sf: a pin is named with something the box could have found", () => {
  const hit = reverseCity(sf.index, sf.addresses, {
    lat: 37.77317,
    lng: -122.4275,
  });
  expect(hit).not.toBeNull();
  const said = `the pin was called ${hit?.kind} "${hit?.name}"`;
  expect(hit?.name, said).toBe("323 Buchanan Street");
  expect(tokenize(hit?.name ?? ""), said).not.toHaveLength(0);
});
