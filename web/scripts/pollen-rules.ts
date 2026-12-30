// Which trees make tree pollen, how much, when, and in what color: one table the pollen sources,
// the tiler's manifest entry and the tests all read.

// A city id as the manifest names it.
export type PollenCity = "nyc" | "sf" | "stl" | "phl";

// One named pollen genus, or a family folded into one key.
export interface NamedGenus {
  key: string; // the Latin key the client's toggles and the feed use
  common: string;
  members: readonly string[]; // inventory genera this key collects
  bayAreaOnly: boolean;
}

// The named pollen genera, from which each city's ten slots are picked.
export const NAMED_GENERA: readonly NamedGenus[] = [
  named("Quercus", "Oak"),
  named("Acer", "Maple"),
  named("Ulmus", "Elm"),
  named("Fraxinus", "Ash"),
  named("Platanus", "Planetree"),
  named("Betula", "Birch"),
  named("Morus", "Mulberry"),
  named("Pinus", "Pine"),
  named("Zelkova", "Zelkova"),
  named("Ginkgo", "Ginkgo"),
  { ...named("Olea", "Olive"), bayAreaOnly: true },
  {
    key: "Cupressaceae",
    common: "Cypress and juniper",
    members: [
      "Cupressus",
      "Hesperocyparis",
      "Juniperus",
      "Cupressocyparis",
      "Chamaecyparis",
      "Callitropsis",
    ],
    bayAreaOnly: true,
  },
  { ...named("Alnus", "Alder"), bayAreaOnly: true },
  { ...named("Pistacia", "Chinese pistache"), bayAreaOnly: true },
];

function named(key: string, common: string): NamedGenus {
  return { key, common, members: [key], bayAreaOnly: false };
}

// The Bay Area manifest entry, the only city with the four Bay Area genera.
export const BAY_AREA: PollenCity = "sf";

// Named slots per city; the rest of the named genera fold into the "other" slot.
export const NAMED_SLOTS = 10;
// Slot 10: every wind-pollinated genus without a slot of its own.
export const OTHER_SLOT = 10;
// Slot 11: canopy cover no known-genus crown explains, drawn as a guess.
export const UNNAMED_SLOT = 11;
// The source file's slot for an inventory genus that makes no pollen we count.
export const NO_POLLEN_SLOT = 254;
// Reserved for a tree of unknown genus; v1 writes none.
export const UNKNOWN_SLOT = 255;
// The key slot 10 goes by in the manifest, the feed and the toggles.
export const OTHER_KEY = "other";
// The toggle key for slot 11.
export const UNNAMED_KEY = "unnamed";
// Slot 10's legend name.
export const OTHER_COMMON = "Other wind-pollinated";
// The weight slot 11's city-average mix is drawn at.
export const UNNAMED_WEIGHT = 0.5;

// Wind-pollinated genera that never get a slot of their own; honeylocust is left out on purpose.
const OTHER_MEMBERS: readonly string[] = [
  "Liquidambar",
  "Carya",
  "Juglans",
  "Celtis",
  "Populus",
  "Carpinus",
  "Fagus",
  "Corylus",
  "Ostrya",
  "Casuarina",
];
// Bay Area genera that count as "other" in the other cities.
const OTHER_ELSEWHERE: readonly string[] = ["Alnus", "Olea"];

// What an inventory genus is to pollen in a city: a named key, the "other" slot, or nothing.
export function pollenKeyOf(city: PollenCity, genus: string): string | null {
  const entry = NAMED_GENERA.find((candidate) =>
    candidate.members.includes(genus),
  );
  if (entry !== undefined && (!entry.bayAreaOnly || city === BAY_AREA)) {
    return entry.key;
  } else if (
    OTHER_MEMBERS.includes(genus) ||
    (city !== BAY_AREA && OTHER_ELSEWHERE.includes(genus))
  ) {
    return OTHER_KEY;
  } else {
    return null;
  }
}

// Relative grains per tree (billions a season) from crown area in m²; never shown with a unit.
// Katz, Morris & Batterman 2020 (Ann Arbor) where measured; the rest are marked as assumed.
export function emissionOf(key: string, crownAreaM2: number): number {
  const area = crownAreaM2;
  switch (key) {
    case "Quercus":
      return 0.8 * area + 12; // between Katz's red oak and pin oak
    case "Acer":
      return 0.07 * area + 1; // Katz's maples
    case "Platanus":
      return Math.max(1.87 * area - 26.4, 0.2 * area); // Katz's London plane
    case "Betula":
      return Math.max(1.27 * area - 4.7, 0.2 * area); // Katz's paper birch
    case "Morus":
      return 10 * (0.8 * area + 12); // Katz: about ten times oak
    case "Ulmus":
      return 0.6 * area + 5; // assumed
    case "Fraxinus":
    case "Pistacia":
      return 0.33 * area; // assumed, half the trees female
    default:
      return 0.66 * area; // assumed: the median slope of the measured species
  }
}

// [start, peak, end] as month-day strings.
type Season = readonly [string, string, string];

// Typical flowering dates. Zelkova, Ginkgo, Olea, Cupressaceae, Alnus, Pistacia and "other" are
// unsourced starting values, to be refit against measured counts.
const TYPICAL: Record<PollenCity, Record<string, Season>> = {
  nyc: {
    Acer: ["03-08", "04-02", "05-02"],
    Ulmus: ["03-08", "03-26", "04-15"],
    Betula: ["04-02", "04-20", "05-08"],
    Fraxinus: ["04-08", "04-25", "05-12"],
    Zelkova: ["04-10", "04-25", "05-10"],
    Platanus: ["04-20", "05-04", "05-22"],
    Quercus: ["04-22", "05-10", "06-02"],
    Ginkgo: ["04-25", "05-08", "05-22"],
    Morus: ["04-28", "05-10", "05-28"],
    Pinus: ["05-12", "05-28", "06-18"],
    other: ["03-20", "05-01", "06-10"],
  },
  stl: {
    Acer: ["02-22", "03-15", "04-18"],
    Ulmus: ["02-18", "03-08", "04-01"],
    Betula: ["03-20", "04-05", "04-26"],
    Fraxinus: ["03-25", "04-10", "04-30"],
    Zelkova: ["03-28", "04-12", "04-28"],
    Platanus: ["04-05", "04-18", "05-06"],
    Quercus: ["04-04", "04-22", "05-16"],
    Ginkgo: ["04-12", "04-25", "05-10"],
    Morus: ["04-10", "04-25", "05-12"],
    Pinus: ["04-25", "05-10", "06-01"],
    other: ["03-05", "04-15", "05-25"],
  },
  sf: {
    Acer: ["02-01", "03-05", "04-15"],
    Ulmus: ["02-01", "02-25", "04-01"],
    Betula: ["02-18", "03-20", "04-22"],
    Fraxinus: ["02-01", "03-01", "04-15"],
    Zelkova: ["03-01", "03-25", "04-20"],
    Platanus: ["03-01", "03-25", "04-30"],
    Quercus: ["02-20", "04-01", "05-31"],
    Ginkgo: ["03-15", "04-05", "04-25"],
    Morus: ["03-01", "03-25", "04-30"],
    Pinus: ["03-01", "04-15", "06-15"],
    Alnus: ["01-05", "02-01", "03-10"],
    Cupressaceae: ["01-05", "02-10", "03-31"],
    Pistacia: ["03-25", "04-15", "05-05"],
    Olea: ["04-20", "05-15", "06-15"],
    other: ["01-15", "03-15", "06-15"],
  },
  // New York's, four days earlier for the warmer spring.
  phl: {
    Acer: ["03-04", "03-29", "04-28"],
    Ulmus: ["03-04", "03-22", "04-11"],
    Betula: ["03-29", "04-16", "05-04"],
    Fraxinus: ["04-04", "04-21", "05-08"],
    Zelkova: ["04-06", "04-21", "05-06"],
    Platanus: ["04-16", "04-30", "05-18"],
    Quercus: ["04-18", "05-06", "05-29"],
    Ginkgo: ["04-21", "05-04", "05-18"],
    Morus: ["04-24", "05-06", "05-24"],
    Pinus: ["05-08", "05-24", "06-14"],
    other: ["03-16", "04-27", "06-06"],
  },
};

const DAYS_BEFORE_MONTH = [
  0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334,
];

// A month-day as a non-leap day of the year, January 1 = 1.
export function dayOfYear(monthDay: string): number {
  const [month, day] = monthDay.split("-").map(Number);
  return DAYS_BEFORE_MONTH[month - 1] + day;
}

// A key's typical [start, peak, end] in a city as days of the year.
export function typicalDays(
  city: PollenCity,
  key: string,
): [number, number, number] {
  const season = TYPICAL[city][key];
  if (season === undefined) {
    throw new Error(`no typical flowering dates for ${key} in ${city}`);
  }
  const [start, peak, end] = season.map(dayOfYear);
  return [start, peak, end];
}

// The genus wash's palette index for "Other", which slot 11 borrows.
export const UNNAMED_COLOR = 11;
// Palette indices a pollen slot can take; 11 is reserved for slot 11.
const SLOT_COLORS = 11;

// Palette indices for a city's slots 0..10 in slot order: a key the wash colors keeps that color,
// the rest take the lowest indices no slot of this city holds, with slot 10 last.
export function slotColors(
  slotKeys: readonly string[],
  washGenera: readonly string[],
): number[] {
  const washIndexOf = (key: string): number => {
    const members = NAMED_GENERA.find((entry) => entry.key === key)?.members;
    return members === undefined
      ? -1
      : washGenera.findIndex((genus) => members.includes(genus));
  };
  const colors = slotKeys.map((key) => {
    const index = washIndexOf(key);
    return index >= 0 && index < SLOT_COLORS ? index : -1;
  });
  const held = new Set(colors.filter((color) => color >= 0));
  const free = Array.from({ length: SLOT_COLORS }, (_, index) => index).filter(
    (index) => !held.has(index),
  );
  return colors.map((color) => {
    if (color >= 0) {
      return color;
    } else {
      const next = free.shift();
      if (next === undefined) {
        throw new Error("more pollen slots than palette colors");
      }
      return next;
    }
  });
}
