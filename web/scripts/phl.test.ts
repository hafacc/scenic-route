import { expect, test } from "bun:test";
import { streetOfAddress } from "./dining";
import { CurbIndex, roadTypeOfClass, widePatches } from "./phl";
import { readableSiteName, workName } from "./phl-heritage";
import { medianLine, penndotName } from "./phl-suburbs";
import { projectX, projectY } from "./planar";
import { stations } from "./sidewalks";
import { ROAD_BRIDGE, ROAD_PATH, ROAD_STREET } from "./streets";
import { placedDoors } from "./transit";

test("a centerline class reads as a street, a path or nothing, and a new one throws", () => {
  expect(roadTypeOfClass(4, "LOCUST ST")).toBe(ROAD_STREET);
  expect(roadTypeOfClass(12, "LOCUST WALK")).toBe(ROAD_PATH);
  expect(roadTypeOfClass(2, "BENJAMIN FRANKLIN BRG")).toBe(ROAD_BRIDGE);
  expect(roadTypeOfClass(1, "SCHUYLKILL EXPY")).toBeNull();
  expect(() => roadTypeOfClass(99, "NEW ST")).toThrow("99");
});

test("a street is as wide as the curbs beside it stand apart", () => {
  const curbs = new CurbIndex();
  const [x, y] = [projectX(-75.165), projectY(39.95)];
  curbs.add(x - 50, y - 4, x + 50, y - 4);
  curbs.add(x - 50, y + 5, x + 50, y + 5);
  const [middle] = stations(
    [
      { lat: 39.95, lng: -75.1651 },
      { lat: 39.95, lng: -75.1649 },
    ],
    Number.POSITIVE_INFINITY,
  );
  expect(curbs.widthFeet(middle)).toBe(30);
  expect(new CurbIndex().widthFeet(middle)).toBe(0);
});

test("PennDOT's street words read as the city writes them", () => {
  expect(penndotName("SIXTYNINTH ST BL")).toBe("69TH ST BLVD");
  expect(penndotName("LONG ", "LANE")).toBe("LONG LANE");
  expect(penndotName("WEST CHESTER PK")).toBe("WEST CHESTER PIKE");
  expect(penndotName(null, undefined)).toBe("");
});

test("a divided road is drawn midway between its roadways", () => {
  const { line, meters } = medianLine(
    [
      [-75.27, 39.96],
      [-75.26, 39.96],
    ],
    [
      [-75.271, 39.9602],
      [-75.259, 39.9602],
    ],
  );
  expect(line[0][1]).toBeCloseTo(39.9601, 6);
  expect(line[1][0]).toBeCloseTo(-75.26, 6);
  expect(meters).toBeCloseTo(22.3, 1);
});

test("register names and untitled works read as a person would say them", () => {
  expect(readableSiteName("Poth, Frederick A., Houses")).toBe(
    "Frederick A. Poth Houses",
  );
  expect(readableSiteName("Lazaretto, The")).toBe("The Lazaretto");
  expect(workName("Untitled", "Felch, Bernard")).toBe(
    "Artwork by Bernard Felch",
  );
  expect(workName("Oracle", "Felch, Bernard")).toBe("Oracle");
});

test("only a patch wider than the disk is cleared, up to its corners' rounding", () => {
  const size = 40;
  const mask = new Uint8Array(size * size);
  const fill = (from: number, to: number) => {
    for (let row = from; row < to; row++) {
      mask.fill(1, row * size + from, row * size + to);
    }
  };
  fill(2, 8);
  fill(14, 35);
  const cleared = widePatches(mask, size, 6);
  expect(cleared[5 * size + 5]).toBe(0);
  expect(cleared[24 * size + 24]).toBe(1);
  expect(cleared[24 * size + 14]).toBe(1);
  expect(cleared[24 * size + 13]).toBe(0);
});

test("a cafe license's street is its address less the house number", () => {
  expect(streetOfAddress("901-03 SOUTH ST")).toBe("SOUTH ST");
  expect(streetOfAddress("1523 E PASSYUNK AVE")).toBe("E PASSYUNK AVE");
});

test("a door in the roadway moves to its sidewalk, and one mapped twice goes", () => {
  const door = {
    stationId: "31034",
    kind: "stair",
    entry: true,
    exit: true,
    sides: 3,
  } as const;
  const placed = placedDoors([
    { ...door, lat: 39.9618231, lng: -75.2594896 },
    { ...door, lat: 39.9510055, lng: -75.1968555 },
    { ...door, lat: 39.962001, lng: -75.260604 },
  ]);
  expect(placed.map(({ lat }) => lat)).toEqual([39.961897, 39.962001]);
});
