import { CutQueue } from "./cut-queue";
import {
  type PathStrokes,
  type StrokeSink,
  traceStrokes,
} from "./path-strokes";
import type { TileCoords } from "./protocol";
import type { VectorTileRequest } from "./source";
import {
  encodeVectorTile,
  type TileFeature,
  type TileTags,
  VECTOR_EXTENT,
} from "./vector-tile";

// Cut and encoded here, where the routing graph is, a frame's budget at a time.

// What a frame may spend cutting strokes before the rest waits for the next one.
const FRAME_BUDGET_MS = 6;

const TILE_PIXELS = 256;

/** One set of strokes and the properties every line of it carries. */
interface TaggedStrokes {
  strokes: PathStrokes;
  tags: TileTags;
}

/** Strokes cut on request, a piece at a time; `reach` is a line's widest width in px at the tile's zoom. */
export interface StrokeSource {
  /** Do one more piece of the work the tile's strokes need; false once there is none left. */
  prepare(coords: TileCoords, reach: number): boolean;
  /** The stroke sets reaching the tile; more than one where they are cut per cell or per band. */
  strokes(coords: TileCoords, reach: number): TaggedStrokes[];
}

/** A source whose strokes are all cut already. */
export function readyStrokes(sets: readonly TaggedStrokes[]): StrokeSource {
  const all = [...sets];
  return { prepare: () => false, strokes: () => all };
}

/** Traces a tile's lines into its own units, tagged `tags`; a ring repeats its first point to close. */
export function lineCollector(
  features: TileFeature[],
  tags: TileTags,
): StrokeSink {
  const scale = VECTOR_EXTENT / TILE_PIXELS;
  let line: [number, number][] = [];
  const add = (x: number, y: number): void => {
    const point: [number, number] = [
      Math.round(x * scale),
      Math.round(y * scale),
    ];
    const last = line[line.length - 1];
    if (!last || last[0] !== point[0] || last[1] !== point[1]) {
      line.push(point);
    }
  };
  return {
    moveTo(x, y) {
      line = [];
      features.push({ type: "line", line, tags });
      add(x, y);
    },
    lineTo: add,
    closePath() {
      line.push([line[0][0], line[0][1]]);
    },
    arc() {},
  };
}

function abortError(): DOMException {
  return new DOMException("the tile was aborted", "AbortError");
}

const IGNORED: StrokeSink = {
  moveTo() {},
  lineTo() {},
  closePath() {},
  arc() {},
};

/** Answers a vector source's tiles with the strokes reaching them, cut and encoded between frames. */
export default class StrokeTiles {
  private source: StrokeSource | null = null;
  // Tiles whose strokes are not yet cut.
  private readonly waiting = new CutQueue<object>();
  // Tiles asked for before any strokes; each is released with the first strokes, or null on dispose.
  private readonly held = new Set<(source: StrokeSource | null) => void>();
  private frame = 0;

  constructor(
    // The source layer the lines are written into.
    private readonly sourceLayer: string,
    // A line's widest reach in px at a tile's level: the margin a tile takes strokes from.
    private readonly reach: number,
    // Called when the strokes change, to encode the tiles again.
    private readonly onChange: () => void,
  ) {}

  /** Swap in new strokes: the first answers the tiles held for them, a later one encodes the tiles again. */
  setSource(source: StrokeSource): void {
    const first = this.source === null;
    this.source = source;
    if (first) {
      const held = [...this.held];
      this.held.clear();
      for (const release of held) {
        release(source);
      }
    } else {
      this.onChange();
    }
  }

  /** Stop cutting, and give up on the tiles held for strokes. */
  dispose(): void {
    cancelAnimationFrame(this.frame);
    this.frame = 0;
    this.waiting.clear();
    const held = [...this.held];
    this.held.clear();
    for (const release of held) {
      release(null);
    }
  }

  /**
   * The vector tile request answering a source's tiles.
   *
   * Held until strokes arrive rather than answered empty, since an empty tile says the ground is bare.
   */
  readonly request: VectorTileRequest = (coords, signal) => {
    const source = this.source;
    if (source) {
      return this.cut(source, coords, signal);
    } else {
      return new Promise<Uint8Array>((resolve, reject) => {
        const release = (arrived: StrokeSource | null): void => {
          signal.removeEventListener("abort", abort);
          if (arrived) {
            resolve(this.cut(arrived, coords, signal));
          } else {
            reject(abortError());
          }
        };
        const abort = (): void => {
          this.held.delete(release);
          reject(abortError());
        };
        this.held.add(release);
        signal.addEventListener("abort", abort, { once: true });
      });
    }
  };

  private cut(
    source: StrokeSource,
    coords: TileCoords,
    signal: AbortSignal,
  ): Promise<Uint8Array> {
    const reach = this.reach;
    const token = {};
    const features: TileFeature[] = [];
    let sets: TaggedStrokes[] | null = null;
    let traced = 0;
    return new Promise<Uint8Array>((resolve, reject) => {
      signal.addEventListener(
        "abort",
        () => {
          this.waiting.drop(token);
          reject(abortError());
        },
        { once: true },
      );
      this.waiting.add(token, {
        // Cells first, then one stroke set traced per step.
        prepare: () => {
          if (sets === null && source.prepare(coords, reach)) {
            return true;
          }
          sets ??= source.strokes(coords, reach);
          if (traced < sets.length) {
            const { strokes, tags } = sets[traced];
            traceStrokes(
              lineCollector(features, tags),
              IGNORED,
              strokes,
              coords,
              reach,
            );
            traced += 1;
          }
          return traced < sets.length;
        },
        send: () => {
          // A line too short to leave its first unit has nothing to draw.
          const lines = features.filter(
            (feature) => feature.type === "line" && feature.line.length > 1,
          );
          resolve(encodeVectorTile({ [this.sourceLayer]: lines }));
        },
      });
      this.schedule();
    });
  }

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
