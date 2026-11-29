import type { ThemeName } from "../theme/palette";
import { CutQueue } from "./cut-queue";
import { collectStrokes, type PathStrokes, strokeWidth } from "./path-strokes";
import type { TileCoords } from "./protocol";
import type { DrawRequest, TileRequest } from "./source";

// Cut here, where the routing graph is, and stroked in the tile worker, where the raster costs no frame.

// What a frame may spend cutting strokes before the rest waits for the next one.
const FRAME_BUDGET_MS = 6;

/** Strokes cut on request, a piece at a time. */
export interface StrokeSource {
  /** Do one more piece of the work the tile's strokes need; false once there is none left. */
  prepare(coords: TileCoords, width: number): boolean;
  /** The stroke sets reaching the tile; more than one where they are cut per cell. */
  strokes(coords: TileCoords, width: number): PathStrokes[];
}

/** A source whose strokes are all cut already. */
export function readyStrokes(strokes: PathStrokes): StrokeSource {
  const sets = [strokes];
  return { prepare: () => false, strokes: () => sets };
}

/** Painted opaque and faded as a layer, so strokes that overlap never add up. */
export default class StrokeTiles {
  private source: StrokeSource | null = null;
  // Tiles whose strokes are not yet cut.
  private readonly waiting = new CutQueue<object>();
  private frame = 0;

  constructor(
    private readonly color: Record<ThemeName, string>,
    // Called when the strokes change, to draw the tiles again.
    private readonly onChange: () => void,
  ) {}

  /** Swap in new strokes and draw the tiles again. */
  setSource(source: StrokeSource): void {
    this.source = source;
    this.onChange();
  }

  /** Stop cutting. */
  dispose(): void {
    cancelAnimationFrame(this.frame);
    this.frame = 0;
    this.waiting.clear();
  }

  /** The tile request answering a source's tiles; empty until strokes arrive. */
  readonly request: TileRequest = (coords, signal) => {
    const source = this.source;
    if (!source) {
      return null;
    }
    const width = strokeWidth(coords.z);
    const token = {};
    return new Promise<DrawRequest>((resolve, reject) => {
      signal.addEventListener(
        "abort",
        () => {
          this.waiting.drop(token);
          reject(new DOMException("the tile was aborted", "AbortError"));
        },
        { once: true },
      );
      this.waiting.add(token, {
        prepare: () => source.prepare(coords, width),
        send: () => {
          // The tile's own lines only, flattened, so the worker holds no more of the city than it draws.
          const { lines, ends } = collectStrokes(
            source.strokes(coords, width),
            coords,
            width,
          );
          resolve({
            params: { kind: "strokes", color: this.color, width, lines, ends },
            transfer: [lines.buffer, ends.buffer],
          });
        },
      });
      this.schedule();
    });
  };

  private schedule(): void {
    if (this.frame === 0 && this.waiting.size > 0) {
      this.frame = requestAnimationFrame(() => {
        this.frame = 0;
        const started = performance.now();
        this.waiting.frame(() => performance.now() - started > FRAME_BUDGET_MS);
        this.schedule();
      });
    }
  }
}
