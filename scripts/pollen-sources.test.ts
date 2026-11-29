import { describe, expect, test } from "bun:test";
import {
  emissionOf,
  NO_POLLEN_SLOT,
  OTHER_KEY,
  OTHER_SLOT,
  slotColors,
} from "./pollen-rules";
import {
  decodePollen,
  encodePollen,
  type PollenTrees,
  pollenSources,
  rankSlots,
} from "./pollen-sources";

const NYC_WASH = [
  "Quercus",
  "Platanus",
  "Acer",
  "Gleditsia",
  "Tilia",
  "Prunus",
  "Pyrus",
  "Zelkova",
  "Ulmus",
  "Ginkgo",
  "Styphnolobium",
];
const SF_WASH = [
  "Platanus",
  "Prunus",
  "Pyrus",
  "Magnolia",
  "Tristaniopsis",
  "Pittosporum",
  "Acer",
  "Quercus",
  "Ficus",
  "Metrosideros",
  "Lophostemon",
];
const STL_WASH = [
  "Acer",
  "Quercus",
  "Pyrus",
  "Ulmus",
  "Fraxinus",
  "Cercis",
  "Platanus",
  "Tilia",
  "Pinus",
  "Prunus",
  "Liquidambar",
];

const TEN = [
  "Quercus",
  "Acer",
  "Ulmus",
  "Fraxinus",
  "Platanus",
  "Betula",
  "Morus",
  "Pinus",
  "Zelkova",
  "Ginkgo",
];

function countsOf(keys: readonly string[]): Map<string, number> {
  return new Map(keys.map((key, index) => [key, 1000 - index]));
}

function treesOf(genera: readonly string[]): PollenTrees {
  const names = ["", ...new Set(genera.filter((genus) => genus !== ""))];
  return {
    length: genera.length,
    lat: Float64Array.from(genera, (_, index) => 40.7 + index * 1e-4),
    lng: Float64Array.from(genera, (_, index) => -73.9 - index * 1e-4),
    genus: Uint16Array.from(genera, (genus) => names.indexOf(genus)),
    genera: names,
  };
}

describe("the pollen source file", () => {
  test("round-trips its records", () => {
    const records = [
      { lng: -73.9876543, lat: 40.7123456, crownDm: 42, slot: 3, emission: 1 },
      { lng: -122.4, lat: 37.77, crownDm: 255, slot: 254, emission: 0 },
      { lng: -90.2, lat: 38.6, crownDm: 0, slot: 10, emission: 65535 },
    ];
    const decoded = decodePollen(encodePollen(records));
    expect(decoded.length).toBe(3);
    decoded.forEach((record, index) => {
      expect(record.lng).toBeCloseTo(records[index].lng, 6);
      expect(record.lat).toBeCloseTo(records[index].lat, 6);
      expect(record.crownDm).toBe(records[index].crownDm);
      expect(record.slot).toBe(records[index].slot);
      expect(record.emission).toBe(records[index].emission);
    });
  });

  test("rejects a wrong magic", () => {
    const bytes = encodePollen([]);
    bytes[0] = "X".charCodeAt(0);
    expect(() => decodePollen(bytes)).toThrow();
  });
});

describe("slot ranking", () => {
  test("picks the ten commonest named genera and folds the rest into other", () => {
    const sfNamed = [...TEN, "Olea", "Cupressaceae", "Alnus", "Pistacia"];
    const order = rankSlots("sf", countsOf(sfNamed));
    expect(order.length).toBe(11);
    expect(order[OTHER_SLOT]).toBe(OTHER_KEY);
    expect(new Set(order.slice(0, 10))).toEqual(new Set(TEN));
  });

  test("orders the slots by typical peak", () => {
    const order = rankSlots("nyc", countsOf(TEN));
    expect(order).toEqual([
      "Ulmus",
      "Acer",
      "Betula",
      "Fraxinus",
      "Zelkova",
      "Platanus",
      "Ginkgo",
      "Quercus",
      "Morus",
      "Pinus",
      OTHER_KEY,
    ]);
  });

  test("a city missing a genus has fewer named slots", () => {
    expect(rankSlots("stl", countsOf(["Quercus", "Acer"]))).toEqual([
      "Acer",
      "Quercus",
      OTHER_KEY,
    ]);
  });
});

describe("the color rule", () => {
  test("reproduces New York's example", () => {
    const order = rankSlots("nyc", countsOf(TEN));
    const colors = slotColors(order, NYC_WASH);
    const colorOf = Object.fromEntries(
      order.map((key, index) => [key, colors[index]]),
    );
    expect(colorOf).toMatchObject({
      Quercus: 0,
      Platanus: 1,
      Acer: 2,
      Zelkova: 7,
      Ulmus: 8,
      Ginkgo: 9,
    });
    // The rest take 3, 4, 5, 6 and 10 in slot order, slot 10 last.
    expect(
      ["Betula", "Fraxinus", "Morus", "Pinus", OTHER_KEY].map(
        (key) => colorOf[key],
      ),
    ).toEqual([3, 4, 5, 6, 10]);
  });

  test("gives eleven distinct indices in every city", () => {
    for (const [city, wash, extra] of [
      ["nyc", NYC_WASH, []],
      ["stl", STL_WASH, []],
      ["sf", SF_WASH, ["Olea", "Cupressaceae", "Alnus", "Pistacia"]],
    ] as const) {
      const colors = slotColors(
        rankSlots(city, countsOf([...TEN, ...extra])),
        wash,
      );
      expect(colors.length).toBe(11);
      expect(new Set(colors).size).toBe(11);
      expect(colors.every((color) => color >= 0 && color <= 10)).toBe(true);
    }
  });
});

describe("pollen sources", () => {
  test("a honeylocust is named but makes no pollen", () => {
    const trees = treesOf(["Gleditsia", "Quercus", ""]);
    const sources = pollenSources("nyc", trees, Float64Array.of(3, 3, 3));
    const records = decodePollen(sources.bytes);
    // The unknown genus is not written.
    expect(records.length).toBe(2);
    expect(records[0].slot).toBe(NO_POLLEN_SLOT);
    expect(records[0].emission).toBe(0);
    expect(sources.slots[records[1].slot].key).toBe("Quercus");
    expect(sources.slots.map((slot) => slot.slot)).toEqual([0, OTHER_SLOT]);
    expect(records[1].emission).toBeGreaterThan(0);
  });

  test("a Bay Area genus counts as other elsewhere and as itself in the Bay Area", () => {
    const trees = treesOf(["Olea", "Cupressus"]);
    const radii = Float64Array.of(2, 2);
    const nyc = decodePollen(pollenSources("nyc", trees, radii).bytes);
    expect(nyc.map((record) => record.slot)).toEqual([
      OTHER_SLOT,
      NO_POLLEN_SLOT,
    ]);
    const sf = pollenSources("sf", trees, radii);
    expect(sf.slots.map((slot) => slot.key)).toEqual([
      "Cupressaceae",
      "Olea",
      OTHER_KEY,
    ]);
  });

  test("mix is a slot's emission over every known-genus crown", () => {
    const trees = treesOf(["Quercus", "Tilia"]);
    const sources = pollenSources("nyc", trees, Float64Array.of(2, 2));
    const area = Math.PI * 4;
    const oak = sources.slots.find((slot) => slot.key === "Quercus");
    expect(oak?.mix).toBeCloseTo(
      Math.round(emissionOf("Quercus", area) * 10) / 10 / (2 * area),
      6,
    );
  });
});

describe("the emission rules", () => {
  test("one value per rule", () => {
    const area = 100;
    expect(emissionOf("Quercus", area)).toBeCloseTo(92);
    expect(emissionOf("Acer", area)).toBeCloseTo(8);
    expect(emissionOf("Platanus", area)).toBeCloseTo(160.6);
    expect(emissionOf("Platanus", 10)).toBeCloseTo(2); // the 0.2A floor
    expect(emissionOf("Betula", area)).toBeCloseTo(122.3);
    expect(emissionOf("Betula", 3)).toBeCloseTo(0.6); // the 0.2A floor
    expect(emissionOf("Morus", area)).toBeCloseTo(920);
    expect(emissionOf("Ulmus", area)).toBeCloseTo(65);
    expect(emissionOf("Fraxinus", area)).toBeCloseTo(33);
    expect(emissionOf("Pistacia", area)).toBeCloseTo(33);
    for (const key of [
      "Pinus",
      "Zelkova",
      "Ginkgo",
      "Olea",
      "Cupressaceae",
      "Alnus",
      OTHER_KEY,
    ]) {
      expect(emissionOf(key, area)).toBeCloseTo(66);
    }
  });
});
