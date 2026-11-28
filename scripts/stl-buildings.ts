// St. Louis: the city's own footprints and heights, the county corridor's and East St. Louis's
// Overture footprints, all measured off the 2017 Missouri and 2019 Illinois flights.

import type { HeightedBuilding } from "./geometry";
import { buildLandTest } from "./land-filter";
import {
  fetchAreaBuildings,
  type Reading,
  readHeights,
  vertexMean,
} from "./overture-buildings";
import { fetchStlCityBuildings } from "./stl-city-buildings";

// The city gives some towers on a block-sized footprint their podium's height (One Metropolitan
// Square: 30 m against 181), so there a measurement this much taller wins. Smaller footprints are
// left alone: a garage under a tree reads as the tree.
const CITY_UNDER_RATIO = 0.7;
const CITY_BLOCK_CELLS = 1_000;

function measureCity(
  city: readonly HeightedBuilding[],
  readings: readonly Reading[],
): HeightedBuilding[] {
  const measured = new Map(
    readings.map((reading) => [reading.feature, reading]),
  );
  let raised = 0;
  const buildings = city.map((building, index) => {
    const reading = measured.get(index);
    const roof = reading?.roofMeters ?? 0;
    if (
      (reading?.cells ?? 0) >= CITY_BLOCK_CELLS &&
      building.heightMeters < CITY_UNDER_RATIO * roof
    ) {
      raised += 1;
      return { ...building, heightMeters: roof };
    } else {
      return building;
    }
  });
  console.error(
    `st. louis city: ${raised} of ${city.length} heights raised to the measurement, on footprints of ${CITY_BLOCK_CELLS} m² or more that read under ${CITY_UNDER_RATIO} of it`,
  );
  return buildings;
}

// Heights come from `tiler ndsm`; all three are read first, so an unrun pass throws before any download.
// The land test is the build's own rather than the ingest's, so the readings line up by index.
export async function fetchStlBuildings(): Promise<HeightedBuilding[]> {
  const cityReadings = await readHeights("stl-city");
  const countyReadings = await readHeights("stl-county");
  const eastReadings = await readHeights("east-st-louis");
  const city = measureCity(await fetchStlCityBuildings(), cityReadings);
  const measured = [
    ...(await fetchAreaBuildings("stl-county", countyReadings)),
    ...(await fetchAreaBuildings("east-st-louis", eastReadings)),
  ];
  // A county building straddling the city line is already one of the city's.
  const inCityBuilding = buildLandTest(city.map(({ polygon }) => polygon));
  const outside = measured.filter(
    ({ polygon }) => !inCityBuilding(vertexMean(polygon)),
  );
  console.error(
    `st. louis: ${outside.length} measured footprints kept, ${measured.length - outside.length} inside a city footprint dropped`,
  );
  return [...city, ...outside];
}
