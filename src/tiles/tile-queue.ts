import type { DoneMessage, DrawMessage } from "./protocol";

/** Draws `message` into a bitmap, or null once `current` has turned false by the time its data loads. */
export type Rasterize = (
  message: DrawMessage,
  current: () => boolean,
) => Promise<ImageBitmap | null>;

/** The worker's per-tile bookkeeping, apart from the renderers so a test can inject its own. */
export class TileQueue {
  // Tiles still drawing.
  private readonly inFlight = new Set<number>();

  constructor(
    private readonly rasterize: Rasterize,
    private readonly report: (
      message: DoneMessage,
      transfer: Transferable[],
    ) => void,
  ) {}

  /** Start drawing a tile; its bitmap or error is reported once, unless it is canceled first. */
  draw(message: DrawMessage): void {
    const { tileKey } = message;
    this.inFlight.add(tileKey);
    this.rasterize(message, () => this.inFlight.has(tileKey)).then(
      (bitmap) => {
        if (this.inFlight.delete(tileKey) && bitmap) {
          this.report({ type: "done", tileKey, bitmap }, [bitmap]);
        } else {
          bitmap?.close();
        }
      },
      (error: Error) => {
        if (this.inFlight.delete(tileKey)) {
          this.report({ type: "done", tileKey, error: error.message }, []);
        }
      },
    );
  }

  /** Drop a tile MapLibre aborted; nothing is reported for it. */
  cancel(tileKey: number): void {
    this.inFlight.delete(tileKey);
  }
}
