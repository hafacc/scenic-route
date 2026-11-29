import { expect, test } from "bun:test";
import type { DoneMessage, DrawMessage } from "./protocol";
import { TileQueue } from "./tile-queue";

// Each load waits on its own resolver, so a test can cancel a tile mid-load.
interface Load {
  resolve: () => void;
  reject: (error: Error) => void;
}

const BITMAP = { close: () => undefined } as unknown as ImageBitmap;

function harness() {
  const loads: Load[] = [];
  const done: DoneMessage[] = [];
  const queue = new TileQueue(
    (_message, current) =>
      new Promise<void>((resolve, reject) => {
        loads.push({ resolve, reject });
      }).then(() => (current() ? BITMAP : null)),
    (message) => {
      done.push(message);
    },
  );
  const draw = (tileKey: number): void => {
    queue.draw({
      type: "draw",
      tileKey,
      coords: { x: 0, y: 0, z: 15 },
      ratio: 1,
      params: { kind: "commercial" },
    } satisfies DrawMessage);
  };
  return { queue, loads, done, draw };
}

async function flush(): Promise<void> {
  for (let turn = 0; turn < 10; turn++) {
    await Promise.resolve();
  }
}

test("a drawn tile reports its bitmap once", async () => {
  const { loads, done, draw } = harness();
  draw(1);
  loads[0].resolve();
  await flush();
  expect(done).toEqual([{ type: "done", tileKey: 1, bitmap: BITMAP }]);
});

test("a tile canceled mid-load reports nothing", async () => {
  const { queue, loads, done, draw } = harness();
  draw(1);
  queue.cancel(1);
  loads[0].resolve();
  await flush();
  expect(done).toEqual([]);
});

test("a failed load reports its error", async () => {
  const { loads, done, draw } = harness();
  draw(1);
  loads[0].reject(new Error("offline"));
  await flush();
  expect(done).toEqual([{ type: "done", tileKey: 1, error: "offline" }]);
});

test("a canceled tile's failure reports nothing", async () => {
  const { queue, loads, done, draw } = harness();
  draw(1);
  queue.cancel(1);
  loads[0].reject(new Error("offline"));
  await flush();
  expect(done).toEqual([]);
});

test("an encoded tile reports its bytes, transferred", async () => {
  const bytes = new ArrayBuffer(4);
  const done: DoneMessage[] = [];
  const transfers: Transferable[][] = [];
  const queue = new TileQueue(
    async () => bytes,
    (message, transfer) => {
      done.push(message);
      transfers.push(transfer);
    },
  );
  queue.draw({
    type: "draw",
    tileKey: 2,
    coords: { x: 0, y: 0, z: 14 },
    ratio: 1,
    params: { kind: "tree-dots", file: "nyc.bin" },
  });
  await flush();
  expect(done).toEqual([{ type: "done", tileKey: 2, bytes }]);
  expect(transfers).toEqual([[bytes]]);
});
