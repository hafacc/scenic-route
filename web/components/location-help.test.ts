import { expect, test } from "bun:test";
import { blockedLocationHint } from "./location-help";

const IPHONE =
  "Mozilla/5.0 (iPhone; CPU iPhone OS 18_7 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko)";
const SAFARI = `${IPHONE} Version/27.0 Mobile/15E148 Safari/604.1`;
const ANDROID =
  "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko)";
const CHROME = `${ANDROID} Chrome/148.0.0.0 Mobile Safari/537.36`;
const SAMSUNG = `${ANDROID} SamsungBrowser/29.0 Chrome/136.0.0.0 Mobile Safari/537.36`;
const MAC =
  "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/27.0 Safari/605.1.15";
const WINDOWS =
  "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/148.0.0.0 Safari/537.36";
const GENERIC =
  "Location access is blocked — enable it in your browser settings.";

test("installed on android points at chrome's site settings", () => {
  const hint = blockedLocationHint(CHROME, 5, true);
  expect(hint).toContain(
    "in Chrome, open ⋮ › Settings › Site settings › Location and allow scenic.hafa.cc",
  );
  expect(hint).toContain("Android Settings › Apps › Chrome › Permissions");
  expect(hint).not.toContain("iOS");
});

test("installed from another android browser names no chrome menu", () => {
  const hint = blockedLocationHint(SAMSUNG, 5, true);
  expect(hint).toContain("the browser you installed it from");
  expect(hint).not.toMatch(/iOS|Chrome/);
});

test("installed on iphone and ipad points at the app in location services", () => {
  const app = `${IPHONE} Mobile/15E148`;
  const hint = blockedLocationHint(app, 5, true);
  expect(hint).toContain(
    "iOS Settings › Privacy & Security › Location Services › Scenic Route",
  );
  expect(blockedLocationHint(MAC, 5, true)).toBe(hint);
});

test("a chrome tab on android points at the site controls", () => {
  const hint = blockedLocationHint(CHROME, 5, false);
  expect(hint).toContain("⋮ › Site controls › Permissions");
  expect(hint).toContain("Android Settings › Apps › Chrome › Permissions");
});

test("a safari tab on iphone points at safari websites", () => {
  expect(blockedLocationHint(SAFARI, 5, false)).toContain(
    "Location Services › Safari Websites",
  );
});

test("other phone browsers get the general wording", () => {
  expect(blockedLocationHint(SAMSUNG, 5, false)).toBe(GENERIC);
  expect(
    blockedLocationHint(
      `${IPHONE} CriOS/148.0.0.0 Mobile/15E148 Safari/604.1`,
      5,
      false,
    ),
  ).toBe(GENERIC);
});

test("desktop gets the general wording, in a tab or installed", () => {
  for (const agent of [MAC, WINDOWS]) {
    for (const standalone of [false, true]) {
      expect(blockedLocationHint(agent, 0, standalone)).toBe(GENERIC);
    }
  }
});
