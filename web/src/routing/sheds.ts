// Reads the shed file (src/routing/shed-file.ts); layout in scripts/README.md, rationale in DESIGN.md.

import { fetchFeed } from "../data/feeds";
import { durableKey, edgeDurableKey, type RoutingGraph } from "./graph";
import { hasSheds } from "./shed-cities";
import {
  CONFIDENCE_SCALE,
  DEPTH_SCALE,
  FRACTION_SCALE,
  parseShedFile,
} from "./shed-file";

// Unmeasured; DOB requires 8 ft of clearance and typical decks run 12-15 ft.
export const DECK_HEIGHT_METERS = 4;

// The measured feed's median is 3.7 m.
export const DEFAULT_DECK_DEPTH_METERS = 4;

// BC 3307.6.2 and the standard 8 ft frame make this the narrowest buildable deck; less is mismeasured.
export const MIN_DECK_DEPTH_METERS = 2.4;

// The fallback sits at the building line, since the measurement ran from it.
export function measuredDepth(depth: number): number {
  return depth > 0 ? depth : DEFAULT_DECK_DEPTH_METERS;
}

// The extra goes outward, since the curb is only an inset off a centerline while the lot line is evidence.
export function deckDepth(depth: number): number {
  return Math.max(MIN_DECK_DEPTH_METERS, measuredDepth(depth));
}

// The feed drops permits for a few days around a renewal, so a gap this short is one shed.
export const MERGE_TOLERANCE_DAYS = 14;
const MILLISECONDS_PER_DAY = 86_400_000;
const EPOCH_MS = Date.UTC(2026, 2, 2); // the first day the file has, day 0

// The earliest day the map has scaffolding for, as the date picker's "YYYY-MM-DD".
export const SHED_EPOCH_DAY = new Date(EPOCH_MS).toISOString().slice(0, 10);

// Per city, placed against that city's graph alone; a feed, found through the pointer (src/data/feeds.ts).
export function shedUrl(cityId: string): string {
  return `sheds/${cityId}/sheds.tsv`;
}

// `edge` is -1 when this graph has no edge by the file's durable key.
export interface ShedSpan {
  edge: number;
  t0: number;
  t1: number;
  // Meters across the pavement; 0 where unmeasured, which readers turn into the fallback.
  depth: number;
}

// A permit's runs, merged across renewal gaps, as of the day asked about.
export interface Shed {
  first: number; // day number of the first day it stood
  close: number | null; // day number of the last, or null while it is still up
  confidence: number; // 0..1, how much to trust the placement (the prototype's confidence column)
  spans: ShedSpan[];
}

// Spans hold durable keys; a query copies them before resolving edges.
interface ShedJob {
  runs: number[]; // first and last day number of each run, ascending; an open run ends on `seen`
  confidence: number;
  spans: ShedSpan[];
}

export interface ShedHistory {
  graphKeyHash: string; // FNV-1a 64 of the graph's durable key space, as routing/version.json spells it
  seen: number; // the newest usable DOB snapshot the file was built through
  jobs: ShedJob[];
}

// By local calendar date, since sheds' dates are New York calendar days.
export function shedDay(date: Date): number {
  const midnight = Date.UTC(
    date.getFullYear(),
    date.getMonth(),
    date.getDate(),
  );
  return Math.round((midnight - EPOCH_MS) / MILLISECONDS_PER_DAY);
}

function dayOf(iso: string): number {
  return Math.round((Date.parse(iso) - EPOCH_MS) / MILLISECONDS_PER_DAY);
}

export function decodeSheds(text: string): ShedHistory {
  const file = parseShedFile(text);
  const seen = dayOf(file.seen);
  return {
    graphKeyHash: file.keySpace,
    seen,
    jobs: file.records.map((record) => ({
      runs: record.runs.flatMap((run) => [
        dayOf(run.first),
        run.last === null ? seen : dayOf(run.last),
      ]),
      confidence: record.confidence / CONFIDENCE_SCALE,
      spans: record.spans.map((span) => ({
        edge: durableKey(span.sourceId, span.side, span.ordinal),
        t0: span.t0 / FRACTION_SCALE,
        t1: span.t1 / FRACTION_SCALE,
        depth: span.depth / DEPTH_SCALE,
      })),
    })),
  };
}

// The merged stretch of runs holding `day`; the last stays open while a renewal could still extend it.
function standingOn(job: ShedJob, seen: number, day: number): Shed | null {
  const { runs } = job;
  let first = runs[0];
  let last = runs[1];
  for (let run = 2; run <= runs.length; run += 2) {
    if (run < runs.length && runs[run] - last <= MERGE_TOLERANCE_DAYS) {
      last = runs[run + 1];
      continue;
    }
    const close =
      run === runs.length && seen - last < MERGE_TOLERANCE_DAYS ? null : last;
    if (first <= day && (close === null || day <= close)) {
      return {
        first,
        close,
        confidence: job.confidence,
        spans: job.spans.map((span) => ({ ...span })),
      };
    }
    first = runs[run];
    last = runs[run + 1];
  }
  return null;
}

// An unknown key leaves the span at -1 rather than dropping it; every consumer skips negatives.
function resolveSpans(graph: RoutingGraph, sheds: readonly Shed[]): void {
  const wanted = new Map<number, number>();
  for (const shed of sheds) {
    for (const span of shed.spans) {
      wanted.set(span.edge, -1);
    }
  }
  for (let edge = 0; edge < graph.edgeCount; edge++) {
    const key = edgeDurableKey(graph, edge);
    if (wanted.has(key)) {
      wanted.set(key, edge);
    }
  }
  for (const shed of sheds) {
    for (const span of shed.spans) {
      span.edge = wanted.get(span.edge) as number;
    }
  }
}

// Gated on the whole key space: single keys can move (2,284 did) and f32 bytes differ by platform.
function sameGraph(graph: RoutingGraph, history: ShedHistory): boolean {
  return graph.keyHash === history.graphKeyHash;
}

// None when placed against a different graph.
export function shedsOn(
  graph: RoutingGraph,
  history: ShedHistory,
  day: number,
): Shed[] {
  if (!sameGraph(graph, history)) {
    return [];
  }
  const standing: Shed[] = [];
  for (const job of history.jobs) {
    const shed = standingOn(job, history.seen, day);
    if (shed !== null) {
      standing.push(shed);
    }
  }
  resolveSpans(graph, standing);
  return standing;
}

const historyPromises = new Map<string, Promise<ShedHistory>>();

async function fetchText(path: string): Promise<string> {
  const response = await fetchFeed(path);
  if (!response.ok) {
    throw new Error(`${path}: ${response.status} ${response.statusText}`);
  }
  return response.text();
}

// Placed against no graph, so every graph reads it as standing nothing.
const NO_SHEDS: ShedHistory = { graphKeyHash: "none", seen: 0, jobs: [] };

// A city with no shed file gets an empty history without a fetch, which would only 404.
export function loadSheds(cityId: string): Promise<ShedHistory> {
  if (!hasSheds(cityId)) {
    return Promise.resolve(NO_SHEDS);
  }
  let history = historyPromises.get(cityId);
  if (!history) {
    history = fetchText(shedUrl(cityId))
      .then(decodeSheds)
      .catch((error: unknown) => {
        historyPromises.delete(cityId); // a failed load must not be memoized
        throw error;
      });
    historyPromises.set(cityId, history);
  }
  return history;
}
