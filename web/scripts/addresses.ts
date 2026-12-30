// Gzipped because Pages serves .bin uncompressed.
// A rebuild renumbers streets, so public/search/<city>.bin.gz must be rebuilt in the same change.

import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { constants, gzipSync } from "node:zlib";
import {
  ADDRESS_FORMAT,
  ADDRESS_MAGIC,
  COORD_SCALE,
  compareHouseNumbers,
  type HouseNumber,
  NYC_BOROUGHS,
  packExtra,
  parseHouseNumber,
} from "../src/search/address-format";
import { ALAMEDA_PLACES } from "./alameda";
import {
  envelopeQuery,
  featureCount,
  featurePages,
  keysetPages,
} from "./arcgis";
import { cachedFile } from "./cache";
import { boxOf, writeVarint, zigzag } from "./geometry";
import { fetchBytes, type HttpRequest } from "./http";
import { loadLandContext } from "./land";
import type { Bounds } from "./manifest";
import {
  fetchPhlOutlines,
  insideAdded,
  PHL_SERVICES,
  phlPages,
} from "./phl-land";
import { parseWktPoint } from "./socrata";

const PUBLIC_DIR = join(import.meta.dirname, "..", "public");
const ADDRESS_DIR = join(PUBLIC_DIR, "addresses");

// An address is four varints: number, extra, latitude, longitude.
const MAX_VARINT_BYTES = 5;
const MAX_ADDRESS_BYTES = 4 * MAX_VARINT_BYTES;
const REQUEST_TIMEOUT_MS = 300_000;
const MAX_ATTEMPTS = 4;

// One dropped connection in a minutes-long download shouldn't fail the monthly job.
function download(name: string): HttpRequest {
  return {
    timeoutMs: REQUEST_TIMEOUT_MS,
    attempts: MAX_ATTEMPTS,
    onFailedAttempt: ({ error, attemptNumber }) => {
      console.error(
        `addresses: ${name}: attempt ${attemptNumber}/${MAX_ATTEMPTS} failed: ${error}`,
      );
    },
  };
}

export interface AddressRow {
  street: string; // upper case, as the source writes it
  place: string; // borough or municipality
  number: HouseNumber;
  lat: number;
  lng: number;
}

// Quantized before the sort so duplicate rows become identical, not merely close.
interface Placed {
  number: HouseNumber;
  latUnits: number;
  lngUnits: number;
}

// A name in one place: New York's five Court Streets are five of these.
interface Street {
  name: string;
  place: string;
  addresses: Placed[];
}

export interface EncodedAddresses {
  bytes: Uint8Array;
  names: number; // distinct street names
  streets: number; // (name, place) pairs
  addresses: number; // after the dedupe
}

// NUL: street names may contain any printable character.
const KEY_SEPARATOR = "\u0000";

// By code unit: the order clients binary-search the blobs in.
function compareText(left: string, right: string): number {
  if (left === right) {
    return 0;
  } else {
    return left < right ? -1 : 1;
  }
}

function samePlace(left: Placed, right: Placed | undefined): boolean {
  return (
    right !== undefined &&
    compareHouseNumbers(left.number, right.number) === 0 &&
    left.latUnits === right.latUnits &&
    left.lngUnits === right.lngUnits
  );
}

export function encodeAddresses(rows: readonly AddressRow[]): EncodedAddresses {
  const byStreet = new Map<string, Street>();
  for (const { street, place, number, lat, lng } of rows) {
    const placed = {
      number,
      latUnits: Math.round(lat * COORD_SCALE),
      lngUnits: Math.round(lng * COORD_SCALE),
    };
    const key = [street, place].join(KEY_SEPARATOR);
    const existing = byStreet.get(key);
    if (existing === undefined) {
      byStreet.set(key, { name: street, place, addresses: [placed] });
    } else {
      existing.addresses.push(placed);
    }
  }

  const streets = [...byStreet.values()].sort(
    (left, right) =>
      compareText(left.name, right.name) ||
      compareText(left.place, right.place),
  );
  for (const street of streets) {
    street.addresses.sort(
      (left, right) =>
        compareHouseNumbers(left.number, right.number) ||
        left.latUnits - right.latUnits ||
        left.lngUnits - right.lngUnits,
    );
    // The sources list one row per unit, so a six-flat is six identical rows.
    street.addresses = street.addresses.filter(
      (address, index) => !samePlace(address, street.addresses[index - 1]),
    );
  }
  const addresses = streets.reduce(
    (sum, street) => sum + street.addresses.length,
    0,
  );

  const names = [...new Set(streets.map((street) => street.name))].sort();
  const nameIndex = new Map(names.map((name, index) => [name, index]));
  const places = [...new Set(streets.map((street) => street.place))].sort();
  const placeIndex = new Map(places.map((place, index) => [place, index]));

  const encoder = new TextEncoder();
  const nameBlob = encoder.encode(names.join("\n"));
  const placeBlob = encoder.encode(places.join("\n"));
  const bytes = new Uint8Array(
    ADDRESS_MAGIC.length +
      1 +
      3 * MAX_VARINT_BYTES +
      nameBlob.length +
      placeBlob.length +
      streets.length * 3 * MAX_VARINT_BYTES +
      addresses * MAX_ADDRESS_BYTES,
  );

  let offset = 0;
  for (const character of ADDRESS_MAGIC) {
    bytes[offset] = character.charCodeAt(0);
    offset += 1;
  }
  bytes[offset] = ADDRESS_FORMAT;
  offset += 1;
  for (const blob of [nameBlob, placeBlob]) {
    offset = writeVarint(bytes, offset, blob.length);
    bytes.set(blob, offset);
    offset += blob.length;
  }
  offset = writeVarint(bytes, offset, streets.length);

  for (const street of streets) {
    offset = writeVarint(bytes, offset, nameIndex.get(street.name) ?? 0);
    offset = writeVarint(bytes, offset, placeIndex.get(street.place) ?? 0);
    offset = writeVarint(bytes, offset, street.addresses.length);
    let previousMajor = 0;
    let previousLat = 0;
    let previousLng = 0;
    for (const { number, latUnits, lngUnits } of street.addresses) {
      const extra = packExtra(number);
      offset = writeVarint(
        bytes,
        offset,
        zigzag(number.major - previousMajor) * 2 + (extra === 0 ? 0 : 1),
      );
      if (extra !== 0) {
        offset = writeVarint(bytes, offset, extra);
      }
      offset = writeVarint(bytes, offset, zigzag(latUnits - previousLat));
      offset = writeVarint(bytes, offset, zigzag(lngUnits - previousLng));
      previousMajor = number.major;
      previousLat = latUnits;
      previousLng = lngUnits;
    }
  }

  return {
    bytes: bytes.subarray(0, offset),
    names: names.length,
    streets: streets.length,
    addresses,
  };
}

// RFC 4180; the header row names the columns.
function* csvRecords(
  text: string,
  columns: readonly string[],
): Generator<string[]> {
  let record: string[] = [];
  let field = "";
  let quoted = false;
  let indices: number[] | null = null;

  const endRecord = (): string[] | null => {
    record.push(field);
    field = "";
    const finished = record;
    record = [];
    if (finished.length === 1 && finished[0] === "") {
      return null;
    } else if (indices === null) {
      indices = columns.map((column) => {
        const index = finished.indexOf(column);
        if (index < 0) {
          throw new Error(`the export has no ${column} column`);
        }
        return index;
      });
      return null;
    } else {
      return indices.map((index) => finished[index] ?? "");
    }
  };

  for (let cursor = 0; cursor < text.length; cursor++) {
    const character = text[cursor];
    if (quoted) {
      if (character !== '"') {
        field += character;
      } else if (text[cursor + 1] === '"') {
        field += '"';
        cursor += 1;
      } else {
        quoted = false;
      }
    } else if (character === '"') {
      quoted = true;
    } else if (character === ",") {
      record.push(field);
      field = "";
    } else if (character === "\n" || character === "\r") {
      if (character === "\r" && text[cursor + 1] === "\n") {
        cursor += 1;
      }
      const fields = endRecord();
      if (fields !== null) {
        yield fields;
      }
    } else {
      field += character;
    }
  }
  if (record.length > 0 || field !== "") {
    const fields = endRecord();
    if (fields !== null) {
      yield fields;
    }
  }
}

interface Feed {
  name: string;
  collect(): Promise<Collected>;
}

// One CSV export, so the whole dataset comes in one request rather than pages.
interface CsvFeed {
  id: string; // cache entry name
  name: string;
  url: string;
  limit: number;
  columns: readonly string[];
  read(fields: string[]): AddressRow | null;
}

// Null, not 0, where blank: `Number("")` is 0.
function coordinate(text: string): number | null {
  const value = Number(text.trim());
  if (text.trim() === "" || !Number.isFinite(value)) {
    return null;
  } else {
    return value;
  }
}

const NYC_LIMIT = 1_200_000;
const SF_LIMIT = 500_000;

const NYC_ADDRESS_POINT: CsvFeed = {
  id: "nyc",
  name: "NYC AddressPoint",
  url:
    "https://data.cityofnewyork.us/resource/uf93-f8nk.csv?$select=house_number," +
    `full_street_name,boroughcode,the_geom&$limit=${NYC_LIMIT}`,
  limit: NYC_LIMIT,
  columns: ["house_number", "full_street_name", "boroughcode", "the_geom"],
  // Queens hyphenates ("25-07" is house 7 on block 25); "2701-B8" style numbers can't be encoded.
  read([houseNumber, street, boroughCode, geometry]) {
    const number = parseHouseNumber(houseNumber);
    const point = parseWktPoint(geometry);
    const borough = boroughCode.trim();
    const place = Object.hasOwn(NYC_BOROUGHS, borough)
      ? NYC_BOROUGHS[borough]
      : null;
    if (
      number === null ||
      point === null ||
      place === null ||
      street.trim() === ""
    ) {
      return null;
    } else {
      return { street: street.trim(), place, number, ...point };
    }
  },
};

const SAN_FRANCISCO = "San Francisco";

const SF_EAS: CsvFeed = {
  id: "sf",
  name: "SF EAS",
  url:
    "https://data.sf.gov/resource/ramy-di5m.csv?$select=address_number," +
    `address_number_suffix,street_full_street_name,latitude,longitude&$limit=${SF_LIMIT}`,
  limit: SF_LIMIT,
  columns: [
    "address_number",
    "address_number_suffix",
    "street_full_street_name",
    "latitude",
    "longitude",
  ],
  // "269" plus suffix "B" is 269B; a "½" suffix can't be encoded.
  read([addressNumber, suffix, street, latitude, longitude]) {
    const number = parseHouseNumber(`${addressNumber.trim()}${suffix.trim()}`);
    const lat = coordinate(latitude);
    const lng = coordinate(longitude);
    if (
      number === null ||
      lat === null ||
      lng === null ||
      street.trim() === ""
    ) {
      return null;
    } else {
      return { street: street.trim(), place: SAN_FRANCISCO, number, lat, lng };
    }
  },
};

const ALAMEDA_ADDRESS_SERVICE =
  "https://services5.arcgis.com/ROBnTHSNjoZ2Wm1P/arcgis/rest/services/Address_Points/FeatureServer/0";

// 5x the layer's 2,000-row page, allowed by `maxRecordCountFactor`.
const ALAMEDA_PAGE_SIZE = 10_000;
// A floor that catches a truncated read; 296,494 rows at the 2026-08-28 read.
const ALAMEDA_ADDRESS_FLOOR = 250_000;

interface AlamedaRow {
  ST_NUM?: string | null;
  FEANME?: string | null;
  FEATYP?: string | null;
  DIRPRE?: string | null;
  DIRSUF?: string | null;
  MUN?: string | null;
}

interface AlamedaFeature {
  geometry?: { coordinates?: [number, number] } | null;
  properties?: AlamedaRow;
}

function alamedaPageUrl(offset: number): string {
  const url = new URL(`${ALAMEDA_ADDRESS_SERVICE}/query`);
  const codes = Object.keys(ALAMEDA_PLACES)
    .map((code) => `'${code}'`)
    .join(",");
  url.searchParams.set("where", `MUN IN (${codes})`);
  url.searchParams.set("outFields", "ST_NUM,FEANME,FEATYP,DIRPRE,DIRSUF,MUN");
  url.searchParams.set("returnGeometry", "true");
  url.searchParams.set("outSR", "4326");
  // Without an order, an ArcGIS layer may repeat or skip rows between `resultOffset` pages.
  url.searchParams.set("orderByFields", "OBJECTID");
  url.searchParams.set("resultOffset", String(offset));
  url.searchParams.set("resultRecordCount", String(ALAMEDA_PAGE_SIZE));
  url.searchParams.set("maxRecordCountFactor", "5");
  url.searchParams.set("f", "geojson");
  return url.toString();
}

// Spelled as the county centerline, which the routing graph's street names come from: "E 38TH ST".
function alamedaStreet(row: AlamedaRow): string {
  return [row.DIRPRE, row.FEANME, row.FEATYP, row.DIRSUF]
    .map((part) => (part ?? "").trim())
    .filter((part) => part !== "")
    .join(" ")
    .toUpperCase();
}

function alamedaRow(feature: AlamedaFeature): AddressRow | null {
  const row = feature.properties ?? {};
  const place = ALAMEDA_PLACES[(row.MUN ?? "").trim().toUpperCase()];
  const number = parseHouseNumber(row.ST_NUM ?? "");
  const street = alamedaStreet(row);
  const point = feature.geometry?.coordinates;
  if (place === undefined || number === null || street === "" || !point) {
    return null;
  } else {
    const [lng, lat] = point;
    return { street, place, number, lat, lng };
  }
}

const ALAMEDA_ADDRESS_POINTS: Feed = {
  name: "Alameda County Address_Points",
  async collect(): Promise<Collected> {
    const rows: AddressRow[] = [];
    let total = 0;
    const pages = featurePages<AlamedaFeature>({
      pageUrl: alamedaPageUrl,
      pageSize: ALAMEDA_PAGE_SIZE,
      cacheName: "addresses.alameda",
      ...download(ALAMEDA_ADDRESS_POINTS.name),
    });
    for await (const page of pages) {
      for (const feature of page) {
        total += 1;
        const row = alamedaRow(feature);
        if (row !== null) {
          rows.push(row);
        }
      }
      console.error(`  alameda: ${total} addresses`);
    }
    if (total < ALAMEDA_ADDRESS_FLOOR) {
      throw new Error(
        `Alameda County's Address_Points answered ${total} rows over the seven municipalities, too few to be all of them`,
      );
    }
    return { rows, unparsed: total - rows.length };
  },
};

// The county's own layer; the city's has no address points, so its parcels stand in, one per lot.
const STL_COUNTY_ADDRESS_SERVICE =
  "https://maps.stlouisco.com/hosting/rest/services/OpenData/OpenData/FeatureServer/0";
const STL_CITY_PARCEL_SERVICE =
  "https://maps8.stlouis-mo.gov/arcgis/rest/services/ASSESSOR/PARCEL_PTS/MapServer/0";
const STL_PAGE_SIZE = 2_000;
// Floors that catch a truncated read; at the 2026-11-27 read, 106,457 county rows in the
// municipalities, 48,523 unincorporated ones in the land's box and 134,252 parcels.
const STL_COUNTY_FLOOR = 95_000;
const STL_UNINCORPORATED_FLOOR = 44_000;
const STL_CITY_FLOOR = 120_000;
const ST_LOUIS = "St. Louis";

// The corridor municipalities in scripts/stl.ts, by the county's code; unincorporated rows are
// kept where the region's land holds them.
const STL_COUNTY_PLACES: Readonly<Record<string, string>> = {
  BEV: "Beverly Hills",
  BRW: "Brentwood",
  CLY: "Clayton",
  FRT: "Frontenac",
  GLN: "Glendale",
  HLD: "Hillsdale",
  HLH: "Hanley Hills",
  HUN: "Huntleigh",
  KRW: "Kirkwood",
  LAD: "Ladue",
  MPL: "Maplewood",
  MRB: "Marlborough",
  OAK: "Oakland",
  OLV: "Olivette",
  PGD: "Pagedale",
  RKH: "Rock Hill",
  RMH: "Richmond Heights",
  SHR: "Shrewsbury",
  UCT: "University City",
  UPL: "Uplands Park",
  VEH: "Velda Village Hills",
  VEL: "Velda City",
  VIP: "Vinita Park",
  WAR: "Warson Woods",
  WEB: "Webster Groves",
  WEL: "Wellston",
  UNI: "St. Louis County",
};

// The city's street layer, which the graph names come from, writes AVE and LN.
const STL_CITY_STREET_TYPES: Readonly<Record<string, string>> = {
  AV: "AVE",
  LA: "LN",
};

interface PointFeature<Row> {
  geometry?: { coordinates?: [number, number] } | null;
  properties?: Row;
}

function arcgisPageUrl(
  service: string,
  where: string,
  outFields: string,
): (offset: number) => string {
  return (offset) => {
    const url = new URL(`${service}/query`);
    url.searchParams.set("where", where);
    url.searchParams.set("outFields", outFields);
    url.searchParams.set("returnGeometry", "true");
    url.searchParams.set("outSR", "4326");
    url.searchParams.set("orderByFields", "OBJECTID");
    url.searchParams.set("resultOffset", String(offset));
    url.searchParams.set("resultRecordCount", String(STL_PAGE_SIZE));
    url.searchParams.set("f", "geojson");
    return url.toString();
  };
}

// The rows past OBJECTID `after` within the land's box, for a keyset read.
function boxedPageUrl(
  service: string,
  where: string,
  outFields: string,
  box: Bounds,
): (after: number) => string {
  return (after) => {
    const url = new URL(`${service}/query`);
    url.searchParams.set("where", `(${where}) AND OBJECTID > ${after}`);
    envelopeQuery(url, box);
    url.searchParams.set("outFields", outFields);
    url.searchParams.set("returnGeometry", "true");
    url.searchParams.set("outSR", "4326");
    url.searchParams.set("orderByFields", "OBJECTID");
    url.searchParams.set("resultRecordCount", String(STL_PAGE_SIZE));
    url.searchParams.set("f", "geojson");
    return url.toString();
  };
}

interface ArcgisPart {
  id: string;
  where: string;
  // Read within the land's box, and checked against the server's count of it.
  boxed: boolean;
  floor: number;
}

interface ArcgisFeed<Row> {
  name: string;
  service: string;
  parts: readonly ArcgisPart[];
  outFields: string;
  read(row: Row, lat: number, lng: number): AddressRow | null;
}

function partPages<Row>(
  feed: ArcgisFeed<Row>,
  part: ArcgisPart,
  box: Bounds,
): AsyncGenerator<PointFeature<Row>[]> {
  if (part.boxed) {
    return keysetPages<PointFeature<Row & { OBJECTID?: number }>>({
      pageUrl: boxedPageUrl(feed.service, part.where, feed.outFields, box),
      idOf: (feature) => feature.properties?.OBJECTID,
      cacheName: `addresses.${part.id}`,
      ...download(feed.name),
    });
  } else {
    return featurePages<PointFeature<Row>>({
      pageUrl: arcgisPageUrl(feed.service, part.where, feed.outFields),
      pageSize: STL_PAGE_SIZE,
      cacheName: `addresses.${part.id}`,
      ...download(feed.name),
    });
  }
}

function arcgisFeed<Row>(feed: ArcgisFeed<Row>): Feed {
  return {
    name: feed.name,
    async collect(): Promise<Collected> {
      const { onLand, box } = await loadLandContext("stl");
      const rows: AddressRow[] = [];
      let unparsed = 0;
      for (const part of feed.parts) {
        let total = 0;
        let offLand = 0;
        for await (const page of partPages(feed, part, box)) {
          for (const feature of page) {
            total += 1;
            const point = feature.geometry?.coordinates;
            const row =
              point === undefined || feature.properties === undefined
                ? null
                : feed.read(feature.properties, point[1], point[0]);
            if (row === null) {
              unparsed += 1;
            } else if (onLand(row)) {
              rows.push(row);
            } else {
              offLand += 1;
            }
          }
          if (total % 20_000 === 0) {
            console.error(`  ${part.id}: ${total} rows`);
          }
        }
        if (total < part.floor) {
          throw new Error(
            `${feed.name} answered ${total} rows, too few to be all of them`,
          );
        }
        if (part.boxed) {
          const pageUrl = boxedPageUrl(
            feed.service,
            part.where,
            feed.outFields,
            box,
          );
          const count = await featureCount(
            pageUrl(0),
            `addresses.${part.id}`,
            download(feed.name),
          );
          if (total !== count) {
            throw new Error(
              `${feed.name} answered ${total} rows in the land's box, but counts ${count} there`,
            );
          }
        }
        console.error(`  ${part.id}: ${offLand} outside the region's land`);
      }
      return { rows, unparsed };
    },
  };
}

interface StlCountyRow {
  ADRNO?: number | null;
  FULL_NAME?: string | null;
  MUNI?: string | null;
}

// Unincorporated county runs far past the region, so only its rows in the land's box are read.
const STL_UNINCORPORATED = "UNI";

const STL_COUNTY_ADDRESS_POINTS = arcgisFeed<StlCountyRow>({
  name: "St. Louis County Address Points",
  service: STL_COUNTY_ADDRESS_SERVICE,
  parts: [
    {
      id: "stl-county-municipalities",
      where: `STATUS = 'Current' AND MUNI IN (${Object.keys(STL_COUNTY_PLACES)
        .filter((code) => code !== STL_UNINCORPORATED)
        .map((code) => `'${code}'`)
        .join(",")})`,
      boxed: false,
      floor: STL_COUNTY_FLOOR,
    },
    {
      id: "stl-county-unincorporated",
      where: `STATUS = 'Current' AND MUNI = '${STL_UNINCORPORATED}'`,
      boxed: true,
      floor: STL_UNINCORPORATED_FLOOR,
    },
  ],
  outFields: "OBJECTID,ADRNO,FULL_NAME,MUNI",
  read(row, lat, lng) {
    const place = STL_COUNTY_PLACES[(row.MUNI ?? "").trim()];
    const number =
      typeof row.ADRNO === "number" && row.ADRNO > 0
        ? parseHouseNumber(String(row.ADRNO))
        : null;
    const street = (row.FULL_NAME ?? "").trim().toUpperCase();
    if (place === undefined || number === null || street === "") {
      return null;
    } else {
      return { street, place, number, lat, lng };
    }
  },
});

interface StlParcelRow {
  LowAddrNum?: number | null;
  LowAddrSuf?: string | null;
  StPreDir?: string | null;
  StName?: string | null;
  StType?: string | null;
  StSufDir?: string | null;
}

// A lot spanning several numbers is found by its lowest.
const STL_CITY_PARCELS = arcgisFeed<StlParcelRow>({
  name: "City of St. Louis parcel points",
  service: STL_CITY_PARCEL_SERVICE,
  parts: [
    {
      id: "stl-city",
      where: "LowAddrNum > 0",
      boxed: false,
      floor: STL_CITY_FLOOR,
    },
  ],
  outFields: "OBJECTID,LowAddrNum,LowAddrSuf,StPreDir,StName,StType,StSufDir",
  read(row, lat, lng) {
    const number = parseHouseNumber(
      `${row.LowAddrNum ?? ""}${(row.LowAddrSuf ?? "").trim()}`,
    );
    const type = (row.StType ?? "").trim();
    const street = [
      row.StPreDir,
      row.StName,
      STL_CITY_STREET_TYPES[type] ?? type,
      row.StSufDir,
    ]
      .map((part) => (part ?? "").trim())
      .filter((part) => part !== "")
      .join(" ")
      .toUpperCase();
    if (number === null || (row.StName ?? "").trim() === "") {
      return null;
    } else {
      return { street, place: ST_LOUIS, number, lat, lng };
    }
  },
});

interface PhlAddressRow {
  address?: number | null;
  address_suffix?: string | null;
  street_predir?: string | null;
  street_name?: string | null;
  street_suffix?: string | null;
  street_postdir?: string | null;
}

// 667,663 rows on 2026-12-29. A unit's row repeats its building's, so only rows without one are read.
const PHL_ADDRESS_FLOOR = 650_000;

/** Philadelphia's address points, which its own address service geocodes from. */
const PHL_ADDRESS_POINTS: Feed = {
  name: "City of Philadelphia address points",
  async collect(): Promise<Collected> {
    const { onLand } = await loadLandContext("phl");
    const rows: AddressRow[] = [];
    let unparsed = 0;
    let offLand = 0;
    for await (const page of phlPages<PhlAddressRow>({
      cacheName: "addresses.phl",
      service: `${PHL_SERVICES}/AIS_Address_Points/FeatureServer/0`,
      where: "unit_num IS NULL",
      outFields:
        "OBJECTID,address,address_suffix,street_predir,street_name,street_suffix,street_postdir",
      floor: PHL_ADDRESS_FLOOR,
    })) {
      for (const { geometry, properties } of page) {
        const number = parseHouseNumber(
          `${properties?.address ?? ""}${(properties?.address_suffix ?? "").trim()}`,
        );
        const street = [
          properties?.street_predir,
          properties?.street_name,
          properties?.street_suffix,
          properties?.street_postdir,
        ]
          .map((part) => (part ?? "").trim())
          .filter((part) => part !== "")
          .join(" ")
          .toUpperCase();
        if (geometry?.type !== "Point" || number === null || street === "") {
          unparsed += 1;
          continue;
        }
        const [lng, lat] = geometry.coordinates;
        if (onLand({ lat, lng })) {
          rows.push({ street, place: "Philadelphia", number, lat, lng });
        } else {
          offLand += 1;
        }
      }
    }
    console.error(`  phl: ${offLand} outside the region's land`);
    return { rows, unparsed };
  },
};

interface NjAddressRow {
  PRIMARYPT?: string | null;
  STATUS?: string | null;
  ADDNUM_PRE?: string | null;
  ADD_NUMBER?: number | null;
  ADDNUM_SUF?: string | null;
  LST_PNAME?: string | null;
}

const NJ_ADDRESS_FLOOR = 48_000; // 50,769 around Camden on 2026-12-29

/** New Jersey's address points, inside Camden. */
const CAMDEN_ADDRESS_POINTS: Feed = {
  name: "New Jersey address points in Camden",
  async collect(): Promise<Collected> {
    const { camden } = await fetchPhlOutlines();
    const inCamden = await insideAdded("camden");
    const rows: AddressRow[] = [];
    let unparsed = 0;
    let elsewhere = 0;
    for await (const page of phlPages<NjAddressRow>({
      cacheName: "addresses.camden",
      service:
        "https://services2.arcgis.com/XVOqAjTOJ5P6ngMu/arcgis/rest/services/AddressPoints/FeatureServer/0",
      where: "1=1",
      outFields:
        "OBJECTID,PRIMARYPT,STATUS,ADDNUM_PRE,ADD_NUMBER,ADDNUM_SUF,LST_PNAME",
      floor: NJ_ADDRESS_FLOOR,
      box: boxOf(camden),
    })) {
      for (const { geometry, properties: row } of page) {
        const number = parseHouseNumber(
          `${row?.ADDNUM_PRE ?? ""}${row?.ADD_NUMBER ?? ""}${(row?.ADDNUM_SUF ?? "").trim()}`,
        );
        const street = (row?.LST_PNAME ?? "").trim().toUpperCase();
        if (
          geometry?.type !== "Point" ||
          number === null ||
          street === "" ||
          row?.PRIMARYPT !== "Y" ||
          row.STATUS !== "A"
        ) {
          unparsed += 1;
          continue;
        }
        const [lng, lat] = geometry.coordinates;
        if (inCamden({ lat, lng })) {
          rows.push({ street, place: "Camden", number, lat, lng });
        } else {
          elsewhere += 1;
        }
      }
    }
    console.error(`  camden: ${elsewhere} outside the city`);
    return { rows, unparsed };
  },
};

function csvFeed(feed: CsvFeed): Feed {
  return { name: feed.name, collect: () => collectCsv(feed) };
}

interface CityAddresses {
  id: string;
  feeds: readonly Feed[];
}

const CITIES: readonly CityAddresses[] = [
  { id: "nyc", feeds: [csvFeed(NYC_ADDRESS_POINT)] },
  { id: "sf", feeds: [csvFeed(SF_EAS), ALAMEDA_ADDRESS_POINTS] },
  // East St. Louis publishes no address points.
  { id: "stl", feeds: [STL_CITY_PARCELS, STL_COUNTY_ADDRESS_POINTS] },
  // Delaware County's address server was down when this was written, so Upper Darby has none.
  { id: "phl", feeds: [PHL_ADDRESS_POINTS, CAMDEN_ADDRESS_POINTS] },
];

async function fetchCsv(feed: CsvFeed): Promise<string> {
  const path = await cachedFile(`addresses.${feed.id}`, feed.url, () =>
    fetchBytes(feed.url, download(feed.name)),
  );
  return await readFile(path, "utf-8");
}

interface Collected {
  rows: AddressRow[];
  unparsed: number;
}

async function collectCsv(feed: CsvFeed): Promise<Collected> {
  const text = await fetchCsv(feed);
  const rows: AddressRow[] = [];
  let total = 0;
  for (const fields of csvRecords(text, feed.columns)) {
    total += 1;
    const row = feed.read(fields);
    if (row !== null) {
      rows.push(row);
    }
  }
  if (total >= feed.limit) {
    // A dataset that grew past the limit would come back truncated and look complete.
    throw new Error(
      `${feed.name} returned ${total} rows, its whole $limit: raise it, the export was truncated`,
    );
  }
  return { rows, unparsed: total - rows.length };
}

/** Write one city's address file, or every city's. */
export async function updateAddresses(only: string | null): Promise<void> {
  await mkdir(ADDRESS_DIR, { recursive: true });
  for (const city of CITIES.filter(({ id }) => only === null || id === only)) {
    const rows: AddressRow[] = [];
    let unparsed = 0;
    for (const feed of city.feeds) {
      console.error(`addresses: fetching ${feed.name}`);
      const collected = await feed.collect();
      console.error(
        `addresses: ${feed.name}: ${collected.rows.length} rows, ${collected.unparsed} unparsed`,
      );
      // Spreading a million rows into `push` overflows the stack.
      for (const row of collected.rows) {
        rows.push(row);
      }
      unparsed += collected.unparsed;
    }
    const { bytes, names, streets, addresses } = encodeAddresses(rows);
    const gzipped = gzipSync(bytes, { level: constants.Z_BEST_COMPRESSION });
    await writeFile(join(ADDRESS_DIR, `${city.id}.bin.gz`), gzipped);
    console.error(
      `addresses: ${city.id}: ${names} names in ${streets} streets, ` +
        `${addresses} addresses, ${unparsed} unparsed, ${bytes.length} bytes raw, ` +
        `${gzipped.length} gzipped (${(gzipped.length / addresses).toFixed(2)} B/address)`,
    );
  }
}

if (import.meta.main) {
  await updateAddresses(process.argv[2] ?? null);
}
