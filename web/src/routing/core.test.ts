// The subway timetable as the router fetches it: a failed or unreadable read plans without trains,
// says so, and is tried again on the next plan.

import { expect, test } from "bun:test";
import { type CoreCity, localClock, type ReadFile } from "./core";
import { fixtureCore, RUNNER_TIME_ZONE } from "./core.fixture";
import type { PlanReply } from "./protocol";
import {
  ACCESS_SECONDS,
  departureReaching,
  EAST_SIDEWALK,
  fixtureSchedule,
  snapAtNode,
  transitGraph,
  transitWeights,
  WEST_SIDEWALK,
} from "./transit-graph.fixture";

const graph = transitGraph();
const clock = localClock(
  departureReaching(ACCESS_SECONDS).getTime(),
  RUNNER_TIME_ZONE,
);

async function plan(
  core: CoreCity,
  allowTransit = true,
): Promise<PlanReply | null> {
  const weights = transitWeights({ allowTransit });
  await core.ready(clock, weights);
  return core.plan(
    {
      start: snapAtNode(graph, 0, WEST_SIDEWALK),
      dest: snapAtNode(graph, 2, EAST_SIDEWALK),
      clock,
      weights,
    },
    async () => null,
    () => {},
  );
}

// Answers the timetable with each of `answers` in turn, the last one from then on.
function timetableReads(answers: readonly (Uint8Array | Error | null)[]): {
  read: ReadFile;
  count: () => number;
} {
  let reads = 0;
  return {
    read: async (path) => {
      if (!path.startsWith("transit-schedule/")) {
        return null;
      }
      const answer = answers[Math.min(reads, answers.length - 1)];
      reads += 1;
      if (answer instanceof Error) {
        throw answer;
      }
      return answer;
    },
    count: () => reads,
  };
}

test("a timetable that fails to download plans without trains, says so and is fetched again", async () => {
  const reads = timetableReads([
    new Error("offline"),
    new Error("offline"),
    fixtureSchedule(),
  ]);
  const core = fixtureCore(graph, reads.read);
  expect((await plan(core))?.transitMissing).toBe(true);
  expect((await plan(core))?.transitMissing).toBe(true);
  const landed = await plan(core);
  expect(landed?.transitMissing).toBe(false);
  expect(landed?.routes.some((route) => route.result.rides.length > 0)).toBe(
    true,
  );
  expect(reads.count()).toBe(3);
  await plan(core);
  expect(reads.count()).toBe(3);
});

test("a timetable that won't parse leaves the plan standing and is read again", async () => {
  const reads = timetableReads([new Uint8Array([1, 2, 3]), fixtureSchedule()]);
  const core = fixtureCore(graph, reads.read);
  const broken = await plan(core);
  expect(broken?.transitMissing).toBe(true);
  expect(broken?.routes.length).toBeGreaterThan(0);
  expect((await plan(core))?.transitMissing).toBe(false);
  expect(reads.count()).toBe(2);
});

test("a timetable the feed doesn't name yet is asked for again on the next plan", async () => {
  const reads = timetableReads([null, fixtureSchedule()]);
  const core = fixtureCore(graph, reads.read);
  expect((await plan(core))?.transitMissing).toBe(true);
  expect((await plan(core))?.transitMissing).toBe(false);
  expect(reads.count()).toBe(2);
});

test("a lens that doesn't ride never asks for the timetable or misses it", async () => {
  const reads = timetableReads([new Error("offline")]);
  const core = fixtureCore(graph, reads.read);
  expect((await plan(core, false))?.transitMissing).toBe(false);
  expect(reads.count()).toBe(0);
});
