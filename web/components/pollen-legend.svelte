<script lang="ts">
import {
  dayOfYear,
  type Phase,
  phase,
  pollenTable,
} from "../src/pollen/calendar";
import {
  getPollenFeed,
  loadPollenFeed,
  seasonsFor,
  subscribePollenFeed,
} from "../src/pollen/feed";
import {
  getPollenOff,
  setAllPollen,
  subscribePollenFilter,
  togglePollen,
} from "../src/pollen/filter";
import { OTHER_SLOT, UNNAMED_COLOR, UNNAMED_KEY } from "../src/pollen/scale";
import { mapWindAt, subscribeWind, windLine } from "../src/pollen/wind";
import {
  getResolvedDate,
  getResolvedDay,
  parseDay,
  subscribeRouteTime,
} from "../src/route-time/store";
import { genusCss } from "../src/tree-cover/genus";
import { useCity } from "./city-context";
import { fromStore } from "./external-store.svelte";

// One row per pollen source, in flowering order; a row toggles it for the map and the router.

interface Row {
  key: string;
  common: string;
  color: number;
  phase: Phase | null;
}

const active = useCity();
const table = $derived(pollenTable(active().id));
const off = fromStore(subscribePollenFilter, getPollenOff);
const day = fromStore(subscribeRouteTime, getResolvedDay);
// A revision count, since the feed itself is read per city below.
let feedRevision = $state(0);

$effect(() => {
  loadPollenFeed(active().id);
  return subscribePollenFeed(() => {
    feedRevision += 1;
  });
});

const rows = $derived.by((): Row[] => {
  if (!table) {
    return [];
  }
  const date = parseDay(day.current);
  const today = dayOfYear(date);
  void feedRevision;
  const seasonOf = seasonsFor(getPollenFeed(active().id), date.getFullYear());
  const all = table.slots.map((slot) => ({
    key: slot.key,
    common: slot.slot === OTHER_SLOT ? "Other" : slot.common,
    color: slot.color,
    slot: slot.slot,
    phase: phase(seasonOf(slot), today),
  }));
  const named = all.filter((row) => row.slot !== OTHER_SLOT);
  return [
    ...named.filter((row) => row.phase !== null),
    ...named.filter((row) => row.phase === null),
    ...all.filter((row) => row.slot === OTHER_SLOT),
    {
      key: UNNAMED_KEY,
      common: "Unnamed",
      color: UNNAMED_COLOR,
      phase: null,
    },
  ];
});

const flowering = $derived(rows.some((row) => row.phase !== null));
const keys = $derived(rows.map((row) => row.key));
const anyOn = $derived(keys.some((key) => !off.current.has(key)));
// The hour's wind at the map's forecast point, read again as the clock or a forecast moves.
const wind = fromStore(
  (notify) => {
    const stopTime = subscribeRouteTime(notify);
    const stopWind = subscribeWind(notify);
    return () => {
      stopTime();
      stopWind();
    };
  },
  () => windLine(mapWindAt(getResolvedDate().getTime())),
);
</script>

{#if table}
  <div
    class="max-w-full rounded-2xl bg-white/85 px-3 py-2.5 shadow-lg ring-1 ring-black/5 backdrop-blur-md dark:bg-slate-800/80 dark:ring-white/10"
  >
    <div class="mb-1.5 flex min-w-0 items-center justify-between gap-3 px-1">
      <p
        class="truncate text-[11px] font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400"
      >
        Tree pollen
      </p>
      {#if flowering}
        <button
          type="button"
          onclick={() => setAllPollen(!anyOn, keys)}
          class="shrink-0 text-[11px] font-medium uppercase tracking-wide text-slate-500 transition hover:text-slate-600 dark:text-slate-400 dark:hover:text-slate-300"
        >
          {anyOn ? "Clear" : "All"}
        </button>
      {/if}
    </div>
    {#if flowering}
      <ul class="grid grid-cols-1 gap-y-0.5 sm:grid-cols-2 sm:gap-x-3">
        {#each rows as row (row.key)}
          <li>
            <button
              type="button"
              onclick={() => togglePollen(row.key)}
              aria-pressed={!off.current.has(row.key)}
              class={`flex w-full items-center gap-2 rounded-md px-1 py-0.5 text-left text-xs transition hover:bg-black/5 dark:hover:bg-white/10 ${
                off.current.has(row.key) ? "opacity-40" : ""
              }`}
            >
              <span
                class="h-3 w-3 shrink-0 rounded-sm ring-1 ring-black/10 dark:ring-white/10"
                style="background-color: {genusCss(row.color)}"
                aria-hidden="true"
              ></span>
              <span
                class={`truncate ${
                  row.phase === null && row.key !== UNNAMED_KEY
                    ? "text-slate-400 dark:text-slate-500"
                    : "text-slate-700 dark:text-slate-200"
                }`}
              >
                {row.common}
              </span>
              {#if row.phase}
                <span
                  class="ml-auto shrink-0 text-[10px] uppercase tracking-wide text-slate-500 dark:text-slate-400"
                >
                  {row.phase}
                </span>
              {/if}
            </button>
          </li>
        {/each}
      </ul>
      <p class="mt-1.5 px-1 text-[11px] text-slate-500 dark:text-slate-400">
        {wind.current}
      </p>
    {:else}
      <p class="px-1 text-xs text-slate-600 dark:text-slate-300">
        No tree pollen on this date.
      </p>
    {/if}
  </div>
{/if}
