import { expect, test } from "bun:test";
import { repeatable } from "./repaint";

// A repaint starts from the previous draw's context, so the scale and other state would carry over.
test("a repeatable paint starts from the same state every time", () => {
  const calls: string[] = [];
  let scale = 1;
  let alpha = 1;
  const context = {
    reset() {
      calls.push("reset");
      scale = 1;
      alpha = 1;
    },
    scale(x: number) {
      calls.push(`scale ${x}`);
      scale *= x;
    },
  };
  const paint = repeatable(context as never, 2, (target) => {
    calls.push(`draw at ${scale}, alpha ${alpha}`);
    // A renderer is free to leave state behind; the next paint must not inherit it.
    (target as unknown as { scale(x: number): void }).scale(3);
    alpha = 0.5;
  });

  paint();
  paint();

  expect(calls).toEqual([
    "reset",
    "scale 2",
    "draw at 2, alpha 1",
    "scale 3",
    "reset",
    "scale 2",
    "draw at 2, alpha 1",
    "scale 3",
  ]);
});
