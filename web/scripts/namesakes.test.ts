import { expect, test } from "bun:test";
import {
  type Listing,
  namedStation,
  namesakes,
  nameWords,
  tenants,
} from "./namesakes";

const MUSEUM = { lat: 40.7794, lng: -73.9632 };

function listing(
  name: string,
  northMeters = 0,
  overrides: Partial<Listing> = {},
): Listing {
  return {
    name,
    lat: MUSEUM.lat + northMeters / 111_320,
    lng: MUSEUM.lng,
    category: "art_museum",
    prominence: 220,
    addressed: false,
    confidence: 0.9,
    ...overrides,
  };
}

function shop(name: string, northMeters = 0): Listing {
  return listing(name, northMeters, {
    category: "gift_shop",
    prominence: 110,
  });
}

function station(
  name: string,
  northMeters: number,
  overrides: Partial<Listing> = {},
): Listing {
  return listing(name, northMeters, {
    category: "train_station",
    prominence: 240,
    ...overrides,
  });
}

function names(listings: readonly Listing[]): {
  real: number[];
  carriers: number[];
} {
  const { real, carriers } = namesakes(listings, listings);
  return { real: [...real].sort(), carriers: [...carriers].sort() };
}

test("a name is one name however it is spelled", () => {
  const words = nameWords("New York Botanical Garden");
  expect(nameWords("The New York Botanic Gardens")).toEqual(words);
  expect(nameWords("Moma Museum Of Modern Art , Manhattan")).toEqual(
    nameWords("Museum of Modern Art (MOMA)"),
  );
  expect(nameWords("Saint Louis Zoo")).toEqual(nameWords("St. Louis Zoo"));
  expect(nameWords("Queens Museum")).not.toEqual(nameWords("Brooklyn Museum"));
});

test("the museum its neighbors name is the real one, whatever the source is surest of", () => {
  const listings = [
    listing("The Metropolitan Museum of Art"),
    shop("Metropolitan Museum of Art Store", 50),
    listing("Metropolitan Museum of Art", 9000, { confidence: 0.99 }),
    // Near enough to be another door of it.
    listing("Metropolitan Museum of Art", 200),
  ];
  expect(names(listings)).toEqual({ real: [0, 3], carriers: [2] });
});

test("a museum's shop elsewhere is a branch, and the one beside it is not", () => {
  const listings = [
    listing("Metropolitan Museum of Art"),
    shop("Metropolitan Museum of Art Store", 50),
    shop("Metropolitan Museum of Art Bookshop", 60),
    shop("Metropolitan Museum of Art Store at Macy's", 4000),
  ];
  const { branches } = namesakes(listings, listings);
  expect([...branches]).toEqual([3]);
});

test("copies nothing around them names are left as they are", () => {
  const listings = [listing("Whitney Museum"), listing("Whitney Museum", 5000)];
  expect(names(listings)).toEqual({ real: [], carriers: [] });
});

test("two parks of a name both stand unless one is famous", () => {
  const park = { category: "park", prominence: 235 };
  const parks = [
    listing("Columbus Park", 0, park),
    listing("Columbus Park", 5000, park),
  ];
  const around = (count: number) =>
    Array.from({ length: count }, (_, at) =>
      shop(`Columbus Park Kiosk ${at}`, 20),
    );
  expect(names([...parks, ...around(2)]).carriers).toEqual([]);
  expect(names([...parks, ...around(6)]).carriers).toEqual([1]);
  const rental = listing("Columbus Park Bikes", 3000, park);
  expect(names([parks[0], rental, ...around(6)]).carriers).toEqual([1]);
});

test("a shop with a museum's name keeps its place", () => {
  const listings = [
    listing("Transit Museum"),
    listing("Transit Museum", 60),
    shop("Transit Museum Store", 80),
    shop("Transit Museum", 5000),
    listing("Transit Museum", 5000, { prominence: 120, category: "bar" }),
  ];
  expect(names(listings).carriers).not.toContain(4);
});

test("a station called only by its railroad, or an unsure one alone, is not the station", () => {
  const listings = [
    station("Amtrak", 0, { addressed: true, confidence: 0.98 }),
    station("Gateway Amtrak Station", 9000, { confidence: 0.73 }),
    station("Gateway Amtrak Station", 20_000, { confidence: 0.73 }),
    shop("Amtrak Parking", 20_050),
    station("Manayunk", 30_000, { confidence: 0.7 }),
  ];
  expect(names(listings).carriers).toEqual([0, 1]);
});

test("what is at a station is not the station", () => {
  const listings = [
    station("Gray 30th Street Station", 0),
    station("MegaBus at 30th Street Station", 100),
    listing("Museum at Eldridge Street", 100),
    listing("Eldridge Street Synagogue", 110),
    station("MegaBus at 30th Street Station", 5000),
  ];
  expect([...tenants(listings)]).toEqual([1]);
});

test("a station filed under travel is known by its name", () => {
  expect(namedStation("Amtrak 30th Street Station", "travel_service")).toBe(
    true,
  );
  expect(
    namedStation("Greyhound terminal (St. Louis)", "travel_and_transportation"),
  ).toBe(true);
  expect(namedStation("30th Street Station Rail Yard", "travel_service")).toBe(
    false,
  );
  expect(namedStation("Army Recruiting Station", null)).toBe(false);
});
