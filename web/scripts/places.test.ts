import { expect, test } from "bun:test";
import { parseHouseNumber } from "../src/search/address-format";
import {
  buildAddressIndex,
  genericPoints,
  type JoinedAddress,
  type ListedPlace,
  matchAddress,
  misfiledBranches,
  normalizeStreet,
  type PlaceAddressIndex,
  type PlacedAddress,
  type StackedPlace,
  splitAddress,
  toNeighborhoods,
} from "./places";

const HERE = { lat: 40.7, lng: -74 };

function house(number: string, at = HERE): PlacedAddress {
  return { number: parseHouseNumber(number)!, ...at };
}

function index(
  streets: Readonly<Record<string, readonly PlacedAddress[]>>,
): PlaceAddressIndex {
  return buildAddressIndex(
    Object.entries(streets).map(([name, addresses]) => ({ name, addresses })),
  );
}

test("folds the spellings the two files disagree about", () => {
  expect(normalizeStreet("W 39th St")).toBe("W 39 ST");
  expect(normalizeStreet("West Portal Avenue")).toBe("W PORTAL AVE");
  expect(normalizeStreet("03 St")).toBe("3 ST");
  expect(normalizeStreet("O'Farrell St")).toBe("OFARRELL ST");
  expect(normalizeStreet("St. Nicholas Ave")).toBe("ST NICHOLAS AVE");
  expect(normalizeStreet("W  39 ST")).toBe(normalizeStreet("West 39th Street"));
});

test("splits the house number off the front of the line", () => {
  expect(splitAddress("178 Broadway")).toEqual({
    number: { major: 178, minor: 0, suffix: 0 },
    street: "BROADWAY",
  });
  expect(splitAddress("269B Guerrero St")).toEqual({
    number: { major: 269, minor: 0, suffix: 2 },
    street: "GUERRERO ST",
  });
  expect(splitAddress("1 W 39th St")?.street).toBe("W 39 ST");
  // The address file carries no units.
  expect(splitAddress("305 W 39th St Ste 210")?.street).toBe("W 39 ST");
  expect(splitAddress("475 Seaview Ave # H2256")?.street).toBe("SEAVIEW AVE");
});

test("joins an ordinal street to the number-only spelling", () => {
  const addresses = index({ "W 39 ST": [house("305")] });
  expect(matchAddress("305 W 39th St", HERE, addresses)).toEqual({
    street: "W 39 ST",
    houseNumber: { major: 305, minor: 0, suffix: 0 },
    meters: 0,
  });
});

test("joins a spelled-out directional to the abbreviated one", () => {
  const addresses = index({ "WEST PORTAL AVE": [house("124")] });
  expect(matchAddress("124 W Portal Ave", HERE, addresses)?.street).toBe(
    "WEST PORTAL AVE",
  );
});

test("joins a Queens house number written either way", () => {
  const addresses = index({ "LIBERTY AVE": [house("126-10")] });
  const hyphenated = matchAddress("126-10 Liberty Ave", HERE, addresses);
  expect(hyphenated?.houseNumber).toEqual({ major: 126, minor: 10, suffix: 0 });
  // Overture often runs the two halves together.
  expect(matchAddress("12610 Liberty Ave", HERE, addresses)).toEqual(
    hyphenated!,
  );
});

test("keeps a real house number ahead of a run-together Queens one", () => {
  const addresses = index({
    "LIBERTY AVE": [house("126-10"), house("12610")],
  });
  expect(
    matchAddress("12610 Liberty Ave", HERE, addresses)?.houseNumber,
  ).toEqual({ major: 12610, minor: 0, suffix: 0 });
});

test("joins a house number the source padded with a zero", () => {
  const addresses = index({ "IRVING ST": [house("123")] });
  expect(matchAddress("0123 Irving St", HERE, addresses)?.houseNumber).toEqual({
    major: 123,
    minor: 0,
    suffix: 0,
  });
});

test("joins the names the two files disagree about", () => {
  const newYork = index({
    "GRAND CONC": [house("1")],
    "7 AVE": [house("550")],
  });
  expect(matchAddress("1 Grand Concourse", HERE, newYork)?.street).toBe(
    "GRAND CONC",
  );
  expect(matchAddress("550 Fashion Ave", HERE, newYork)?.street).toBe("7 AVE");

  const sanFrancisco = index({
    "BAY SHORE BLVD": [house("2000")],
    "THE EMBARCADERO": [house("1")],
  });
  expect(matchAddress("2000 Bayshore Blvd", HERE, sanFrancisco)?.street).toBe(
    "BAY SHORE BLVD",
  );
  expect(matchAddress("1 Embarcadero", HERE, sanFrancisco)?.street).toBe(
    "THE EMBARCADERO",
  );
});

test("answers null where the place has no doorway to join", () => {
  const addresses = index({ "POLK ST": [house("1517")] });
  expect(matchAddress("Ocean Beach Parking", HERE, addresses)).toBeNull();
  expect(matchAddress("1 Ferry Plz", HERE, addresses)).toBeNull();
  expect(matchAddress("1519 Polk St", HERE, addresses)).toBeNull();
});

test("picks the borough's own house out of the streets that share a name", () => {
  const brooklyn = { lat: 40.686, lng: -73.995 };
  const statenIsland = { lat: 40.643, lng: -74.077 };
  const addresses = index({
    "COURT ST": [house("312", brooklyn), house("312", statenIsland)],
  });
  const hit = matchAddress("312 Court St", statenIsland, addresses);
  expect(hit?.street).toBe("COURT ST");
  expect(hit?.meters).toBeLessThan(1);

  const far = matchAddress(
    "312 Court St",
    { lat: 40.75, lng: -73.98 },
    addresses,
  );
  expect(far?.meters).toBeGreaterThan(7000);
});

// The Bronx files an "S ST", an "N ST" and Manhattan an "E RD", which fold to the same keys.
test("answers with the matched house's own street where two spellings fold to one", () => {
  const bronx = { lat: 40.81, lng: -73.84 };
  const manhattan = { lat: 40.706, lng: -74.003 };
  const statenIsland = { lat: 40.635, lng: -74.13 };
  const queens = { lat: 40.6, lng: -73.82 };
  const addresses = index({
    "S ST": [house("89", bronx)],
    "SOUTH ST": [house("89", manhattan)],
    "N ST": [house("12", bronx)],
    "NORTH ST": [house("12", statenIsland)],
    "E RD": [house("5", manhattan)],
    "EAST RD": [house("5", queens)],
  });
  expect(matchAddress("89 South St", manhattan, addresses)?.street).toBe(
    "SOUTH ST",
  );
  expect(matchAddress("89 S St", bronx, addresses)?.street).toBe("S ST");
  expect(matchAddress("12 North St", statenIsland, addresses)?.street).toBe(
    "NORTH ST",
  );
  expect(matchAddress("5 East Rd", queens, addresses)?.street).toBe("EAST RD");
});

test("one district written down twice is one row, and a community board is none", () => {
  const kept = toNeighborhoods([
    { name: "Herald Square", lat: 40.7503, lng: -73.9878 },
    { name: "Herald Square", lat: 40.7495, lng: -73.988 },
    { name: "Manhattan Community Board 5", lat: 40.75, lng: -73.98 },
    // Chelsea in Manhattan and Chelsea in Staten Island.
    { name: "Chelsea", lat: 40.7465, lng: -74.0015 },
    { name: "Chelsea", lat: 40.6007, lng: -74.1949 },
  ]);
  expect(kept.map((row) => row.name)).toEqual([
    "Chelsea",
    "Chelsea",
    "Herald Square",
  ]);
});

function door(street: string, meters: number, number = "1"): JoinedAddress {
  return { street, houseNumber: parseHouseNumber(number)!, meters };
}

// Off the whole arcminutes HERE sits on.
const STACK_AT = { lat: 40.70123, lng: -74.00456 };

function stacked(
  address: string | null,
  joined: JoinedAddress | null = null,
  // A fraction of a meter, as sources' rounding scatters a shared point.
  jitter = 0,
): StackedPlace {
  return {
    lat: STACK_AT.lat + jitter * 1e-6,
    lng: STACK_AT.lng,
    address,
    joined,
    category: null,
  };
}

test("drops the places on a city's generic point, but not one whose address is there", () => {
  const places = [
    stacked("1350 Bay Shore Blvd"),
    stacked("1825 4th St Fl 6", door("4 ST", 2718)),
    stacked("540 W Rte 66", null, 3),
    stacked("2873 Mission St", door("MISSION ST", 2645), 5),
    stacked("475 West 9th Street, Dallas, TX"),
    stacked("東京都目黒区自由が丘2-16-19"),
    stacked(null),
    stacked("1 Dr Carlton B Goodlett Pl", door("DR CARLTON B GOODLETT PL", 10)),
  ];
  expect(genericPoints(places).map((point) => point.dropped)).toEqual([
    [0, 1, 2, 3, 4, 5, 6],
  ]);
});

test("keeps a building whose tenants all name its street", () => {
  const places = [
    "4 Embarcadero Ctr Ste 1400",
    "4 Embarcadero Ctr",
    "4 Embarcadero Ctr Fl 14",
    "4 Embarcadero Ctr Ste 3800",
    "4 Embarcadero Ctr Lbby",
    "4 Embarcadero Ctr Ste 550",
  ].map((address) => stacked(address));
  expect(genericPoints(places)).toEqual([]);
});

test("keeps a stack too small to tell from a building", () => {
  const places = ["1 A St", "2 B St", "3 C St", "4 D St", "5 E St"].map(
    (address) => stacked(address),
  );
  expect(genericPoints(places)).toEqual([]);
});

test("keeps places a few meters from the point out of its stack", () => {
  const places = ["1 A St", "2 B St", "3 C St", "4 D St", "5 E St"].map(
    (address) => stacked(address),
  );
  // About 11 m north.
  places.push({ ...stacked("6 F St"), lat: STACK_AT.lat + 1e-4 });
  expect(genericPoints(places)).toEqual([]);
});

// 37°47' N, 122°25' W.
const ARCMINUTE = { lat: 47 / 60 + 37, lng: -(25 / 60 + 122) };

test("drops places on a whole arcminute even without addresses, but not one at its own door", () => {
  const at = (northMeters: number, address: string | null = null) => ({
    lat: ARCMINUTE.lat + northMeters / 111_320,
    lng: ARCMINUTE.lng,
    address,
    joined: null,
    category: null,
  });
  const places: StackedPlace[] = [
    at(0),
    at(0.5, "Baghdad by the Bay"),
    { ...at(0, "1 Polk St"), joined: door("POLK ST", 40) },
    { ...at(0), category: "park" },
    // Chained to the point, but off it.
    at(2.4),
    at(4),
  ];
  expect(genericPoints(places).map((point) => point.dropped)).toEqual([[0, 1]]);
  expect(genericPoints([places[0]]).map((point) => point.dropped)).toEqual([
    [0],
  ]);
  expect(genericPoints([at(11)])).toEqual([]);
});

function listed(
  name: string,
  address: string,
  joined: JoinedAddress | null,
  confidence: number,
): ListedPlace {
  return { ...HERE, name, address, joined, category: null, confidence };
}

test("drops a brand's listing filed on its sibling branch's pin", () => {
  const places = [
    listed("Doubletree-Union Station", "1820 Market St", null, 0.56),
    listed(
      "DoubleTree by Hilton St. Louis Forest Park",
      "4550 Forest Park Ave.",
      door("FOREST PARK AVE", 21, "4550"),
      0.99,
    ),
    // The same door spelled with a suite: a tenant, not a misfiled branch.
    listed("DoubleTree Club Lounge", "4550 Forest Park Ave Ste 2", null, 0.6),
  ];
  expect(misfiledBranches(places, index({}))).toEqual([0]);
});

test("keeps a listing on a brand's pin where its own street passes near its number", () => {
  const places = [
    listed("Pi - CWE", "4753 McPherson Ave", null, 0.6),
    listed(
      "Pi Pizzeria",
      "400 N Euclid Ave",
      door("N EUCLID AVE", 2, "400"),
      0.9,
    ),
  ];
  const near = { lat: HERE.lat + 5e-4, lng: HERE.lng };
  expect(
    misfiledBranches(places, index({ "McPherson Ave": [house("4738", near)] })),
  ).toEqual([]);
  // About 550 m off: the street, but not this stretch of it.
  const far = { lat: HERE.lat + 5e-3, lng: HERE.lng };
  expect(
    misfiledBranches(places, index({ "McPherson Ave": [house("4738", far)] })),
  ).toEqual([0]);
  expect(
    misfiledBranches(places, index({ "McPherson Ave": [house("1200", near)] })),
  ).toEqual([0]);
});

test("keeps a listing whose street the address file spells with a suffix", () => {
  const places = [
    listed("Journeys Kidz", "2083 St Louis Galleria", null, 0.6),
    listed(
      "Journeys",
      "2081 St Louis Galleria St",
      door("ST LOUIS GALLERIA ST", 3, "2081"),
      0.9,
    ),
  ];
  expect(misfiledBranches(places, index({}))).toEqual([]);
});

test("keeps a listing named after its own street", () => {
  const places = [
    listed("Belden Taverna", "52 Belden Pl", null, 0.6),
    listed(
      "Belden Physical Therapy",
      "483 Pine St",
      door("PINE ST", 6, "483"),
      0.9,
    ),
  ];
  expect(misfiledBranches(places, index({}))).toEqual([]);
});

test("keeps a listing whose neighbor shares only a common first word", () => {
  const places = Array.from({ length: 12 }, (_, at) =>
    listed(`The Place ${at}`, `${at + 10} Elm St`, null, 0.6),
  );
  places.push(listed("The Shop", "5 Oak St", door("OAK ST", 5, "5"), 0.9));
  expect(misfiledBranches(places, index({}))).toEqual([]);
});
