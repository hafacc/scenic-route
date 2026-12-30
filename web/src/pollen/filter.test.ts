import { expect, test } from "bun:test";
import {
  getPollenOff,
  setAllPollen,
  setPollenOff,
  subscribePollenFilter,
  togglePollen,
} from "./filter";

test("the off set toggles, clears, fills and replaces, telling subscribers each time", () => {
  let heard = 0;
  const unsubscribe = subscribePollenFilter(() => {
    heard += 1;
  });
  setPollenOff([]);
  togglePollen("Quercus");
  expect([...getPollenOff()]).toEqual(["Quercus"]);
  const before = getPollenOff();
  togglePollen("Quercus");
  expect(getPollenOff().size).toBe(0);
  expect(getPollenOff()).not.toBe(before);
  setAllPollen(false, ["Acer", "unnamed"]);
  expect([...getPollenOff()].sort()).toEqual(["Acer", "unnamed"]);
  setAllPollen(true, ["Acer", "unnamed"]);
  expect(getPollenOff().size).toBe(0);
  setPollenOff(["Betula"]);
  expect([...getPollenOff()]).toEqual(["Betula"]);
  unsubscribe();
  expect(heard).toBe(6);
  setPollenOff([]);
  expect(heard).toBe(6);
});
