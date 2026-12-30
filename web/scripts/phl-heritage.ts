// Philadelphia landmarks and public art: the National Register's points, and the city's two art inventories.

import type { NamedPoint } from "./geometry";
import type { LandContext } from "./land";
import { PHL_SERVICES, phlLayer } from "./phl-land";
import { polygonsOf } from "./stl";
import {
  fetchPoints,
  NATIONAL_REGISTER_SERVICE,
  pointOf,
  withoutDuplicates,
} from "./stl-heritage";

// Delaware County's are cut down to Upper Darby's by the land.
const REGISTER_WHERE =
  "((State='PENNSYLVANIA' AND County IN ('Philadelphia','Delaware')) OR (State='NEW JERSEY' AND City='Camden')) AND Status='Listed'";
// Floors that fail a truncated read: 609, 224 and 213 rows on 2026-12-29.
const REGISTER_FLOOR = 570;
const PERCENT_FOR_ART_FLOOR = 210;
const MONUMENT_FLOOR = 200;

/** A register name in reading order: "Poth, Frederick A., Houses" is "Frederick A. Poth Houses". */
export function readableSiteName(name: string): string {
  const tidy = name
    .replace(/\s+/g, " ")
    .replace(/,?\s*$/, "")
    .trim();
  const article = /^([^,]+), The$/.exec(tidy);
  const person =
    /^([^,]+), ((?:(?! and )[^,])+(?:, [A-Z]\.)?), (Jr\., )?(.+)$/.exec(tidy);
  if (article !== null) {
    return `The ${article[1]}`;
  } else if (person !== null) {
    const [, surname, given, suffix, rest] = person;
    const junior = suffix === undefined ? "" : " Jr.";
    return `${given.replace(",", "")} ${surname}${junior} ${rest}`;
  } else {
    return tidy;
  }
}

/** Fetch the National Register's listed sites in the region, on land. */
export async function fetchPhlLandmarks(
  land: LandContext,
): Promise<NamedPoint[]> {
  const rows = await fetchPoints<{ RESNAME?: string }>(
    "nrhp-philadelphia",
    NATIONAL_REGISTER_SERVICE,
    REGISTER_WHERE,
    "OBJECTID,RESNAME",
    REGISTER_FLOOR,
  );
  const landed = rows
    .map((row) => pointOf(row, readableSiteName(row.properties?.RESNAME ?? "")))
    .filter(
      (point): point is NamedPoint => point !== null && land.onLand(point),
    );
  const kept: NamedPoint[] = [];
  withoutDuplicates(landed, kept);
  console.error(
    `  phl landmarks: ${kept.length} of ${rows.length} register rows (${rows.length - landed.length} off land, ${landed.length - kept.length} duplicates)`,
  );
  return kept;
}

/** A work's title, or whose it is when the inventory has none: "Felch, Bernard" is "Artwork by Bernard Felch". */
export function workName(title: string, artist: string): string {
  const named = title.trim();
  const [surname = "", ...given] = artist.trim().split(", ");
  const maker = [...given.slice(0, 1), surname, ...given.slice(1)]
    .join(" ")
    .trim();
  return (named === "" || /^(title unknown|untitled)/i.test(named)) &&
    maker !== ""
    ? `Artwork by ${maker}`
    : named;
}

/** Fetch the works the city's percent-for-art program shows and the parks department's monuments, on land. */
export async function fetchPhlArt(land: LandContext): Promise<NamedPoint[]> {
  const [works, monuments] = await Promise.all([
    phlLayer<{ title?: string; artist?: string }>({
      cacheName: "phl-percent-for-art",
      service: `${PHL_SERVICES}/Percent_for_Art_Public/FeatureServer/0`,
      where: "status='Active'",
      outFields: "OBJECTID,title,artist",
      floor: PERCENT_FOR_ART_FLOOR,
    }),
    phlLayer<{ name?: string }>({
      cacheName: "phl-monuments",
      service: `${PHL_SERVICES}/PPR_Art_Monuments_point/FeatureServer/0`,
      where: "1=1",
      outFields: "OBJECTID,name",
      floor: MONUMENT_FLOOR,
    }),
  ]);
  const program = works.flatMap(({ geometry, properties }): NamedPoint[] => {
    const outer = polygonsOf(geometry)[0]?.[0];
    if (outer === undefined) {
      return [];
    }
    const lngs = outer.map(([lng]) => lng);
    const lats = outer.map(([, lat]) => lat);
    return [
      {
        lat: (Math.min(...lats) + Math.max(...lats)) / 2,
        lng: (Math.min(...lngs) + Math.max(...lngs)) / 2,
        name: workName(properties?.title ?? "", properties?.artist ?? ""),
      },
    ];
  });
  const parks = monuments.flatMap(({ geometry, properties }): NamedPoint[] => {
    if (geometry?.type !== "Point") {
      return [];
    }
    const [lng, lat] = geometry.coordinates;
    return [{ lat, lng, name: (properties?.name ?? "").trim() }];
  });
  const kept: NamedPoint[] = [];
  const counts = [program, parks].map((points) =>
    withoutDuplicates(points.filter(land.onLand), kept),
  );
  console.error(
    `  phl art: ${counts[0]} of ${works.length} percent-for-art works, ${counts[1]} of ${monuments.length} park monuments`,
  );
  return kept;
}
