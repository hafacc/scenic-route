// The Rust core (crates/wasm) as the routing worker and the golden scripts drive it: one city's
// router, and the feed files it reads, fetched on demand since the core reads no files itself.
// The bindings come in through `useCore`, so nothing that merely imports this needs them built.

import type { City } from "../cities";
import type { Wind } from "../pollen/wind";
import manifest from "../tree-cover/manifest.json";
import type { RouteWeights } from "./cost";
import type { FamiliarField } from "./familiar";
import type { GraphIdentity } from "./graph";
import type { PlanReply } from "./protocol";
import type { RouteResult, RouteStep } from "./search";
import { hasSheds } from "./shed-cities";
import type { Snap } from "./snap";
import type * as Wasm from "./wasm/scenic_wasm";
import type { WaypointPlan } from "./waypoints";

let bindings: typeof Wasm | null = null;

/** Hands over the instantiated bindings every `CoreCity` is built on. */
export function useCore(module: typeof Wasm): void {
  bindings = module;
}

/**
 * Whether a core call trapped (a Rust panic, an allocation failure): then that instance is unusable,
 * since its memory may be corrupt and the object that trapped stays marked as in use.
 */
export function isTrap(error: unknown): boolean {
  return error instanceof WebAssembly.RuntimeError;
}

/** A fresh instance after a trap; every `CoreCity` built before it is unusable and must be dropped. */
export function restartCore(): void {
  bindings?.__wbg_reset_state();
}

/** The departure as the city's wall clock reads it, which every field of the core is keyed on. */
export interface LocalClock {
  year: number;
  month: number; // 1 to 12
  day: number;
  secondsOfDay: number;
  epochMs: number;
}

const formats = new Map<string, Intl.DateTimeFormat>();

/** The instant `dateMs` on the wall clock of `timeZone`. */
export function localClock(dateMs: number, timeZone: string): LocalClock {
  let format = formats.get(timeZone);
  if (format === undefined) {
    format = new Intl.DateTimeFormat("en-US", {
      timeZone,
      hourCycle: "h23",
      year: "numeric",
      month: "numeric",
      day: "numeric",
      hour: "numeric",
      minute: "numeric",
      second: "numeric",
    });
    formats.set(timeZone, format);
  }
  const parts: Record<string, number> = {};
  for (const part of format.formatToParts(new Date(dateMs))) {
    parts[part.type] = Number(part.value);
  }
  return {
    year: parts.year,
    month: parts.month,
    day: parts.day,
    secondsOfDay: parts.hour * 3600 + parts.minute * 60 + parts.second,
    epochMs: dateMs,
  };
}

/** Where a file comes from: deploy data by its unit's hash, or a daily feed through the pointer. */
export type FileKind = "data" | "feed";

/** Reads a file under the data root; null where it does not exist, a throw where it could not be read. */
export type ReadFile = (
  path: string,
  kind: FileKind,
) => Promise<Uint8Array | null>;

/** A z14 pollen-field tile layer's RGBA bytes, or null where the tile does not exist. */
export type ReadTile = (
  layer: number,
  tileX: number,
  tileY: number,
) => Promise<Uint8Array | null>;

/** What a prepare rebuilt and which of the departure's fields are in place. */
export interface PrepareReport {
  rebuilt: boolean;
  shadeRebuilt: boolean;
  shadeLost: boolean;
  fields: Record<"ferries" | "pollen" | "shade" | "sheds" | "transit", boolean>;
}

/** A route as the core returns it: the TS shape plus the priced cost the search found it at. */
export type CoreRoute = RouteResult & { cost: number };

/** The answer to a route request or a drag frame. */
export interface CoreRouteReply {
  result: CoreRoute | null;
  changed: boolean;
  shadeRebuilt: boolean;
  shadeLost: boolean;
}

// A schedule's `<id>.bin` and, once a departure before it asks, `<id>-past.bin`.
interface Schedule {
  current: Uint8Array;
  past: Uint8Array | null;
}

const SLOT_ROWS = "routing/pollen";

// How long a plan runs between looks for a newer request: few looks per plan, and a flipped lens
// doesn't wait out the replaced plan.
const BREATH_MILLIS = 25;

/** One city's router, with the feeds it has fetched so far. */
export class CoreCity {
  private readonly router: Wasm.CityRouter;
  // Each is null until read, and read again after a failure, as the TS fields retried.
  private shadeRead: Promise<boolean> | null = null;
  private shedsRead: Promise<void> | null = null;
  private pollenRead: Promise<boolean> | null = null;
  private readonly schedules = new Map<
    "transit" | "ferries",
    Promise<Schedule | null>
  >();
  private readonly pastRead = new Set<"transit" | "ferries">();

  constructor(
    readonly city: City,
    graph: Uint8Array,
    identity: GraphIdentity,
    private readonly read: ReadFile,
  ) {
    if (bindings === null) {
      throw new Error("the routing core is not started");
    }
    this.router = new bindings.CityRouter(
      graph,
      identity.hash,
      identity.keyHash,
      city,
    );
  }

  /** Releases the router's memory; the city is unusable after. */
  free(): void {
    this.router.free();
  }

  /** The graph's edge count. */
  get edgeCount(): number {
    return this.router.edgeCount();
  }

  /** Fetches what a prepare for this departure and lens reads that the router lacks. */
  async ready(clock: LocalClock, weights: RouteWeights): Promise<void> {
    await Promise.all([
      this.readyShade(clock, weights),
      this.readySheds(weights),
      this.readySchedule("ferries", clock, weights.allowFerries),
      this.readySchedule("transit", clock, weights.allowTransit),
      this.readyPollen(clock, weights),
    ]);
  }

  private async readyShade(
    clock: LocalClock,
    weights: RouteWeights,
  ): Promise<void> {
    if (weights.shade === 0) {
      return;
    }
    const id = this.city.id;
    this.shadeRead ??= this.read(`routing/shade/${id}/bins.json`, "data").then(
      (bins) => {
        this.router.setShade(bins ?? undefined);
        return bins !== null;
      },
      (error: unknown) => {
        console.error("shade routing disabled:", error);
        this.shadeRead = null;
        return false;
      },
    );
    if (!(await this.shadeRead)) {
      return;
    }
    // A bin that fails to load leaves the departure without sun or shade, as the core reports.
    await Promise.all(
      Array.from(this.router.missingShadeBins(clock), async (index) => {
        try {
          const bytes = await this.read(
            `routing/shade/${id}/${index}.bin`,
            "data",
          );
          if (bytes !== null) {
            this.router.addShadeBin(index, bytes);
          }
        } catch (error) {
          console.error("shade routing disabled:", error);
        }
      }),
    );
  }

  private readySheds(weights: RouteWeights): Promise<void> | undefined {
    const reads =
      weights.shade !== 0 || weights.shelter !== 0 || !weights.allowSheds;
    if (!reads || !hasSheds(this.city.id)) {
      return;
    }
    this.shedsRead ??= this.read(`sheds/${this.city.id}/sheds.tsv`, "feed")
      .then((bytes) => {
        if (bytes === null) {
          throw new Error(`no sheds/${this.city.id}/sheds.tsv`);
        }
        this.router.setSheds(new TextDecoder().decode(bytes));
      })
      .catch((error: unknown) => {
        console.error("scaffolding routing disabled:", error);
        this.shedsRead = null;
      });
    return this.shedsRead;
  }

  private async readySchedule(
    kind: "transit" | "ferries",
    clock: LocalClock,
    allowed: boolean,
  ): Promise<void> {
    if (!allowed) {
      return;
    }
    const base = kind === "transit" ? "transit-schedule" : "ferry-schedule";
    const install = (schedule: Schedule): void => {
      if (kind === "transit") {
        this.router.setTransit(schedule.current, schedule.past ?? undefined);
      } else {
        this.router.setFerries(schedule.current, schedule.past ?? undefined);
      }
    };
    let read = this.schedules.get(kind);
    if (read === undefined) {
      // A timetable that is missing, fails to download or won't parse leaves the router as it was
      // and is read again on the next plan.
      read = this.read(`${base}/${this.city.id}.bin`, "feed")
        .then((current) => {
          if (current === null) {
            this.schedules.delete(kind);
            return null;
          }
          const schedule = { current, past: null };
          install(schedule);
          return schedule;
        })
        .catch((error: unknown) => {
          console.error(`${kind} timetable unavailable:`, error);
          this.schedules.delete(kind);
          return null;
        });
      this.schedules.set(kind, read);
    }
    const schedule = await read;
    const needsPast =
      kind === "transit"
        ? this.router.transitNeedsPast(clock)
        : this.router.ferriesNeedPast(clock);
    // Only a day before the standing timetable took effect pays for the history file.
    if (schedule !== null && needsPast && !this.pastRead.has(kind)) {
      this.pastRead.add(kind);
      try {
        schedule.past = await this.read(
          `${base}/${this.city.id}-past.bin`,
          "feed",
        );
        install(schedule);
      } catch (error) {
        console.error(`${kind} timetable unavailable:`, error);
        this.pastRead.delete(kind);
      }
    }
  }

  private async readyPollen(
    clock: LocalClock,
    weights: RouteWeights,
  ): Promise<void> {
    const id = this.city.id;
    if (weights.pollen === 0 || !this.city.overlays.includes("pollen")) {
      return;
    }
    this.pollenRead ??= (async (): Promise<boolean> => {
      const [index, feed] = await Promise.all([
        this.read(`${SLOT_ROWS}/${id}/index.json`, "data"),
        // The year's dates are optional: without them the table's typical seasons stand.
        this.read(`pollen/${id}.json`, "feed").catch(() => null),
      ]);
      if (index === null) {
        throw new Error(`no ${SLOT_ROWS}/${id}/index.json`);
      }
      this.router.setPollen(
        JSON.stringify(manifest),
        id,
        index,
        feed ?? undefined,
      );
      return true;
    })().catch((error: unknown) => {
      console.error("pollen routing disabled:", error);
      this.pollenRead = null;
      return false;
    });
    if (!(await this.pollenRead)) {
      return;
    }
    await Promise.all(
      Array.from(this.router.missingPollenRows(clock), async (slot) => {
        try {
          const bytes = await this.read(
            `${SLOT_ROWS}/${id}/${slot}.bin.gz`,
            "data",
          );
          if (bytes === null) {
            throw new Error(`no ${SLOT_ROWS}/${id}/${slot}.bin.gz`);
          }
          this.router.addPollenRow(slot, bytes);
        } catch (error) {
          console.error("pollen routing disabled:", error);
        }
      }),
    );
  }

  /** The pollen genera the legend has switched off. */
  setPollenOff(off: readonly string[]): void {
    this.router.setPollenOff([...off]);
  }

  /** The page's walk familiarity, or null once the reader opts out or forgets. */
  setFamiliar(field: FamiliarField | null): void {
    this.router.setFamiliar(field?.edges);
  }

  /** Builds the departure's fields from what `ready` fetched. */
  prepare(clock: LocalClock, weights: RouteWeights): PrepareReport {
    return this.router.prepare(clock, weights) as PrepareReport;
  }

  /** One search under the prepared fields. */
  search(start: Snap, dest: Snap, weights: RouteWeights): CoreRoute | null {
    return this.router.search(start, dest, weights) as CoreRoute | null;
  }

  /**
   * The cards for a trip, leaned by the wind when the lens prices pollen; fetches the
   * pollen-field tiles the lean reads through `readTile`. Runs a search at a time, asking
   * `overtaken` between them now and then and after each round of tiles; null once it says yes.
   */
  async plan(
    request: {
      start: Snap;
      dest: Snap;
      clock: LocalClock;
      weights: RouteWeights;
      wind?: readonly (Wind | null)[];
    },
    readTile: ReadTile,
    preview: (result: RouteResult) => void,
    overtaken: () => Promise<boolean> = async () => false,
    breathMillis = BREATH_MILLIS,
  ): Promise<PlanReply | null> {
    const { start, dest, clock, weights, wind } = request;
    this.router.planStart(start, dest, clock, weights, wind, preview);
    let trapped = false;
    try {
      let breathed = performance.now();
      for (;;) {
        const answer = this.router.planStep() as
          | { plan: PlanReply }
          | { missing: [number, number, number][] }
          | undefined;
        if (answer === undefined) {
          if (performance.now() - breathed < breathMillis) {
            continue;
          }
          if (await overtaken()) {
            return null;
          }
          breathed = performance.now();
        } else if ("plan" in answer) {
          return answer.plan;
        } else {
          await this.fetchTiles(answer.missing, readTile);
          if (await overtaken()) {
            return null;
          }
          breathed = performance.now();
        }
      }
    } catch (error) {
      trapped = isTrap(error);
      throw error;
    } finally {
      // A trapped router refuses every call, and goes with its instance.
      if (!trapped) {
        this.router.planCancel();
      }
    }
  }

  // A tile that fails leaves the plan on the core, as the TS lean did.
  private async fetchTiles(
    missing: readonly [number, number, number][],
    readTile: ReadTile,
  ): Promise<void> {
    let warned = false;
    await Promise.all(
      missing.map(async ([layer, tileX, tileY]) => {
        let tile: Uint8Array | null;
        try {
          tile = await readTile(layer, tileX, tileY);
        } catch (error) {
          if (!warned) {
            warned = true;
            console.warn(
              "pollen wind unavailable, routing on the core:",
              error,
            );
          }
          this.router.failTile(layer, tileX, tileY);
          return;
        }
        this.router.addTile(layer, tileX, tileY, tile ?? undefined);
      }),
    );
  }

  /** A route request through the slider cache. */
  route(
    start: Snap,
    dest: Snap,
    clock: LocalClock,
    weights: RouteWeights,
  ): CoreRouteReply {
    return this.router.route(start, dest, clock, weights) as CoreRouteReply;
  }

  /** Begins a drag of one end. */
  dragStart(which: "start" | "dest"): void {
    this.router.dragStart(which);
  }

  /** One drag frame; `anchorSeconds` is the drawn route's trip time for a start drag, else 0. */
  dragMove(
    anchor: Snap,
    moving: Snap,
    clock: LocalClock,
    weights: RouteWeights,
    anchorSeconds: number,
  ): CoreRouteReply {
    return this.router.dragMove(
      anchor,
      moving,
      clock,
      weights,
      anchorSeconds,
    ) as CoreRouteReply;
  }

  /** Ends a drag. */
  dragEnd(): void {
    this.router.dragEnd();
  }

  /** The Google Maps pins along a route's steps. */
  waypoints(
    clock: LocalClock,
    weights: RouteWeights,
    steps: readonly RouteStep[],
  ): WaypointPlan {
    return this.router.waypoints(clock, weights, steps) as WaypointPlan;
  }

  /** Forgets every cached route. */
  resetCache(): void {
    this.router.resetCache();
  }

  /** Drops the last wind plan's rows. */
  clearWind(): void {
    this.router.clearWind();
  }
}
