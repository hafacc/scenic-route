import { afterEach, expect, test } from "bun:test";
import { acquire } from "./magnify";

const realFetch = globalThis.fetch;

afterEach(() => {
  globalThis.fetch = realFetch;
});

function answer(status: number): { asked: number } {
  const calls = { asked: 0 };
  globalThis.fetch = (async () => {
    calls.asked += 1;
    return new Response(null, { status });
  }) as typeof fetch;
  return calls;
}

test("a missing tile is empty ground, asked for once", async () => {
  const calls = answer(404);
  for (let read = 0; read < 2; read++) {
    expect(await acquire("tiles/none/1.webp").source).toEqual({
      bitmap: null,
      failed: false,
    });
  }
  expect(calls.asked).toBe(1);
});

test("a server error is a failure, and is asked for again", async () => {
  for (const status of [429, 503]) {
    const calls = answer(status);
    for (let read = 0; read < 2; read++) {
      expect(await acquire(`tiles/busy/${status}.webp`).source).toEqual({
        bitmap: null,
        failed: true,
      });
    }
    expect(calls.asked).toBe(2);
  }
});
