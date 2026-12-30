import type { DoneMessage, DrawMessage } from "./protocol";

/** A drawn image tile, or an encoded vector tile. */
export type TileOutput = ImageBitmap | ArrayBuffer;

/** Draws or encodes `message`, or null once `current` has turned false by the time its data loads. */
type Produce = (
  message: DrawMessage,
  current: () => boolean,
) => Promise<TileOutput | null>;

/** The worker's per-tile bookkeeping, apart from the renderers so a test can inject its own. */
export class TileQueue {
  // Tiles still drawing.
  private readonly inFlight = new Set<number>();

  constructor(
    private readonly produce: Produce,
    private readonly report: (
      message: DoneMessage,
      transfer: Transferable[],
    ) => void,
  ) {}

  /** Start drawing a tile; its output or error is reported once, unless it is canceled first. */
  draw(message: DrawMessage): void {
    const { tileKey } = message;
    this.inFlight.add(tileKey);
    this.produce(message, () => this.inFlight.has(tileKey)).then(
      (output) => {
        if (!this.inFlight.delete(tileKey) || !output) {
          if (output && !(output instanceof ArrayBuffer)) {
            output.close();
          }
        } else if (output instanceof ArrayBuffer) {
          this.report({ type: "done", tileKey, bytes: output }, [output]);
        } else {
          this.report({ type: "done", tileKey, bitmap: output }, [output]);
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
