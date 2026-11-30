import { afterAll, expect, test } from "bun:test";
import { cityById } from "../cities";
import { pollenTable } from "../pollen/calendar";
import { DEFAULT_WEIGHTS } from "../url-state";
import { RouteContexts } from "./contexts";
import type { RoutingGraph } from "./graph";

const realFetch = globalThis.fetch;
afterAll(() => {
  globalThis.fetch = realFetch;
});

test("a failed pollen field is tried again on the next sync", async () => {
  const city = cityById("nyc");
  if (!city) {
    throw new Error("no nyc");
  }
  expect(pollenTable("nyc")).not.toBeNull();
  let indexReads = 0;
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    if (String(input).endsWith("index.json")) {
      indexReads += 1;
    }
    return new Response(null, { status: 503 });
  }) as typeof fetch;
  const graph = { pollen: null, edgeCount: 4 } as unknown as RoutingGraph;
  const contexts = new RouteContexts();
  const weights = { ...DEFAULT_WEIGHTS, pollen: 1 };
  const date = new Date(2027, 4, 1);
  const off = new Set<string>();
  const original = console.error;
  console.error = () => {};
  try {
    expect(await contexts.syncPollen(graph, city, date, weights, off)).toBe(
      false,
    );
    expect(await contexts.syncPollen(graph, city, date, weights, off)).toBe(
      false,
    );
  } finally {
    console.error = original;
  }
  expect(indexReads).toBe(2);
  expect(graph.pollen).toBeNull();
});
