// Tells the real museum, park or station from the listings that only carry its name. Overture's
// confidence cannot: it is 0.96 sure of a Museum of Modern Art on East 79th Street. What the real
// one has is neighbors that say its name: a shop, an entrance, a garage, a landmark record.

import { tokenize } from "../src/search/search-format";

/** A named point, as evidence of what stands around it. */
export interface Witness {
  /** The display name. */
  name: string;
  /** Degrees north. */
  lat: number;
  /** Degrees east. */
  lng: number;
}

/** A source's listing of a place. */
export interface Listing extends Witness {
  /** The source's category slug. */
  category: string | null;
  /** The category's ranking tier, from 0 to 255, whatever else moves the place's own. */
  prominence: number;
  /** Whether its address joined a door by its pin. */
  addressed: boolean;
  /** The source's confidence, from 0 to 1. */
  confidence: number;
}

// A neighbor this close that says the name is at the place.
const NEIGHBOR_METERS = 300;
// Two pins of one place: the gates of a park, the wings of a museum.
const SAME_GROUND_METERS = 800;
const SAME_BUILDING_METERS = 400;
// A pin with this small a share of the best one's neighbors is as good as alone.
const LONE_SHARE = 0.1;
// Enough neighbors to call a name taken, so a longer name far away borrows it.
const FAMOUS_NEIGHBORS = 5;
// The same for a museum, a zoo or a garden, whose names are rarely shared.
const KNOWN_NEIGHBORS = 2;
// And most of them there; "San Francisco" opens names all over town.
const LOCAL_SHARE = 0.5;
const MIN_NAME_WORDS = 2;
// Enough of a word to tell it by; the endings differ.
const STEM_LETTERS = 6;

// Tiers a region has one of by a name: museums, stadiums, open spaces and stations.
const SINGULAR_PROMINENCE = 210;
// A shop, a restaurant or an office may be named for the place and be where it says.
const TRADES: readonly number[] = [120, 40];

// A station filed under its railroad's name alone says which trains stop, not where it is.
const RAILROADS: ReadonlySet<string> = new Set(
  ["amtrak", "caltrain"].map(fold),
);
// Below this, a railroad's station with no address and no neighbor naming the railroad is a guess.
const SURE_CONFIDENCE = 0.85;

const STATION =
  /^(?:train_station|light_rail_and_subway_station|metro_station)$/;
const OPEN_GROUND = /^(?:.*_park|park|public_plaza|beach|pier|forest)$/;
const WIDE_GROUND = /^(?:zoo|botanical_garden|airport|airport_terminal)$/;
const TRANSIT = /_station$/;
// Strips of coast and trail, which run on past SAME_GROUND_METERS.
const LONG_GROUND = /^(?:beach|hiking_trail|mountain_bike_trail)$/;

const SMALL_WORDS = new Set(["the", "of", "and", "at"]);

const METERS_PER_DEGREE = 111_320;

function metersApart(left: Witness, right: Witness): number {
  const north = left.lat - right.lat;
  const east = (left.lng - right.lng) * Math.cos((left.lat * Math.PI) / 180);
  return Math.hypot(north, east) * METERS_PER_DEGREE;
}

// "Botanic Garden" and "Botanical Gardens", "Saint" and "St", are one name.
function fold(word: string): string {
  if (word === "saint") {
    return "st";
  } else if (word.length > STEM_LETTERS) {
    return word.slice(0, STEM_LETTERS);
  } else {
    return word.length > 3 && word.endsWith("s") ? word.slice(0, -1) : word;
  }
}

function singular({ prominence }: Listing): boolean {
  return prominence >= SINGULAR_PROMINENCE;
}

function spells(word: string, words: readonly string[]): boolean {
  const rest = words.filter((other) => other !== word);
  return (
    word.length >= 3 &&
    [rest, rest.filter((other) => !SMALL_WORDS.has(other))].some(
      (named) => named.map(([initial]) => initial).join("") === word,
    )
  );
}

/** The words that make a name, less articles, its own initials and a trailing ", Manhattan". */
export function nameWords(name: string): string[] {
  const head = name.replace(/\(.*?\)/g, " ").split(/[,|]/, 1)[0];
  const spoken = (text: string): string[] => {
    const words = tokenize(text);
    const meant = words.filter(
      (word) => !SMALL_WORDS.has(word) && !spells(word, words),
    );
    return [...new Set(meant.map(fold))];
  };
  const words = spoken(head);
  return words.length >= MIN_NAME_WORDS ? words : spoken(name);
}

// Which witnesses' names hold a set of words.
class NameTable {
  private readonly holders = new Map<string, Set<number>>();

  constructor(witnesses: readonly Witness[]) {
    witnesses.forEach(({ name }, index) => {
      for (const word of new Set(tokenize(name).map(fold))) {
        const known = this.holders.get(word);
        if (known === undefined) {
          this.holders.set(word, new Set([index]));
        } else {
          known.add(index);
        }
      }
    });
  }

  naming(words: readonly string[]): number[] {
    const sets = words
      .map((word) => this.holders.get(word) ?? new Set<number>())
      .sort((left, right) => left.size - right.size);
    const [rarest, ...others] = sets;
    return rarest === undefined
      ? []
      : [...rarest].filter((index) => others.every((set) => set.has(index)));
  }
}

// How many places around a pin say its name: distinct names, so one filed twice counts once.
function neighborsNaming(
  pin: Listing,
  naming: readonly number[],
  witnesses: readonly Witness[],
): number {
  const names = new Set<string>();
  for (const index of naming) {
    const witness = witnesses[index];
    if (metersApart(pin, witness) <= NEIGHBOR_METERS) {
      names.add(witness.name.toLowerCase());
    }
  }
  names.delete(pin.name.toLowerCase());
  return names.size;
}

/** Which listings are the place they name, by index; those in neither set are left as they are. */
export interface Verdicts {
  /** Listings with neighbors that say their name, of a name filed more than once. */
  real: Set<number>;
  /** Listings that carry a place's name without being it. */
  carriers: Set<number>;
  /** Gift shops of a known place, away from it. */
  branches: Set<number>;
}

/**
 * Tells the listings that are a place from those that only carry its name.
 *
 * Three kinds only carry it: a copy of a museum, park or stadium that nothing around it names,
 * where another copy has neighbors that do; a listing far from the known place its name opens with;
 * and a station that is unsure and alone, or named only for its railroad. `witnesses` holds every
 * named point, the listings included.
 */
export function namesakes(
  listings: readonly Listing[],
  witnesses: readonly Witness[],
): Verdicts {
  const table = new NameTable(witnesses);
  const found = new Set<number>();
  const confirmed = new Set<number>();
  const branches = new Set<number>();
  const groups = new Map<string, { words: string[]; members: number[] }>();
  listings.forEach(({ name, category }, index) => {
    if (TRANSIT.test(category ?? "")) {
      return; // three lines have an "18th Avenue", each of them real
    }
    const words = nameWords(name);
    const key = [...words].sort().join(" ");
    const group = groups.get(key);
    if (group === undefined) {
      groups.set(key, { words, members: [index] });
    } else {
      group.members.push(index);
    }
  });

  const opened = new Map<
    string,
    { real: Listing[]; naming: number[]; best: number }
  >();
  for (const { words, members } of groups.values()) {
    if (
      words.length < MIN_NAME_WORDS ||
      members.filter((index) => singular(listings[index])).length * 2 <
        members.length
    ) {
      continue;
    }
    const naming = table.naming(words);
    const support = members.map((index) =>
      neighborsNaming(listings[index], naming, witnesses),
    );
    const best = Math.max(...support);
    // Two boroughs may each have a Columbus Park, so only a famous park makes its copies suspect.
    const open = members.some((index) =>
      OPEN_GROUND.test(listings[index].category ?? ""),
    );
    if (best < (open ? FAMOUS_NEIGHBORS : 1)) {
      continue; // nothing tells the copies apart
    }
    const backed = members.filter(
      (index, at) =>
        support[at] > best * LONE_SHARE && singular(listings[index]),
    );
    if (backed.length === 0) {
      continue; // what the neighbors name is a shop or an office
    }
    for (const index of backed) {
      confirmed.add(index);
    }
    const real = backed.map((index) => listings[index]);
    const spacious =
      open ||
      members.some((index) => WIDE_GROUND.test(listings[index].category ?? ""));
    const reach = spacious ? SAME_GROUND_METERS : SAME_BUILDING_METERS;
    for (const index of members) {
      const listing = listings[index];
      if (
        !TRADES.includes(listing.prominence) &&
        real.every((other) => metersApart(listing, other) > reach)
      ) {
        found.add(index);
      }
    }
    // Only longer names: the copies are what is in question.
    const longer = naming.filter(
      (index) => nameWords(witnesses[index].name).length > words.length,
    );
    const local = longer.filter((index) =>
      real.some(
        (other) => metersApart(other, witnesses[index]) <= SAME_GROUND_METERS,
      ),
    );
    if (
      best >= (open ? FAMOUS_NEIGHBORS : KNOWN_NEIGHBORS) &&
      local.length >= longer.length * LOCAL_SHARE
    ) {
      opened.set(words.join(" "), { real, naming, best });
    }
  }

  listings.forEach((listing, index) => {
    const shop = listing.category === "gift_shop";
    if (
      !(shop || singular(listing)) ||
      TRANSIT.test(listing.category ?? "") ||
      LONG_GROUND.test(listing.category ?? "") ||
      found.has(index)
    ) {
      return;
    }
    const words = nameWords(listing.name);
    for (let length = MIN_NAME_WORDS; length < words.length; length += 1) {
      const famous = opened.get(words.slice(0, length).join(" "));
      if (
        famous?.real.every(
          (other) => metersApart(listing, other) > SAME_GROUND_METERS,
        ) &&
        (shop ||
          neighborsNaming(listing, famous.naming, witnesses) <=
            famous.best * LONE_SHARE)
      ) {
        (shop ? branches : found).add(index);
      }
    }
  });

  listings.forEach((listing, index) => {
    if (!STATION.test(listing.category ?? "")) {
      return;
    }
    const words = nameWords(listing.name);
    const railroad = words.find((word) => RAILROADS.has(word));
    if (railroad === undefined) {
      return;
    }
    const guessed =
      !listing.addressed &&
      listing.confidence < SURE_CONFIDENCE &&
      neighborsNaming(listing, table.naming([railroad]), witnesses) === 0;
    if (words.length === 1 || guessed) {
      found.add(index);
    }
  });
  for (const index of found) {
    confirmed.delete(index);
  }
  return { real: confirmed, carriers: found, branches };
}

// "MegaBus at 30th Street Station", less the place it is at.
const TENANT = /^.*\S.*?\s(?:at|@)\s+(.+)$/i;

/** Indexes of the listings that say they are at another museum, park or station beside them. */
export function tenants(listings: readonly Listing[]): Set<number> {
  const hosts = listings.filter(singular);
  const table = new NameTable(hosts);
  const found = new Set<number>();
  listings.forEach((listing, index) => {
    const host = singular(listing) ? TENANT.exec(listing.name)?.[1] : undefined;
    if (host === undefined) {
      return;
    }
    const words = nameWords(host);
    const ending = words.join(" ");
    if (
      words.length >= MIN_NAME_WORDS &&
      table
        .naming(words)
        .map((at) => hosts[at])
        .some(
          (other) =>
            other !== listing &&
            !TENANT.test(other.name) &&
            nameWords(other.name).join(" ").endsWith(ending) &&
            metersApart(listing, other) <= NEIGHBOR_METERS,
        )
    ) {
      found.add(index);
    }
  });
  return found;
}

const TRAVEL = /^travel_(?:service|and_transportation)$/;
const STATION_NAME = /\b(?:station|terminal)$/i;

/** Whether a listing its source files under travel at large is a station by its name. */
export function namedStation(name: string, category: string | null): boolean {
  return (
    TRAVEL.test(category ?? "") &&
    STATION_NAME.test(name.replace(/\(.*?\)/g, " ").trim())
  );
}
