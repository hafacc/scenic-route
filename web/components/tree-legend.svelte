<script lang="ts">
import { FiChevronDown, FiChevronRight } from "../src/icons/glyphs";
import type { IconData } from "../src/icons/types";
import { updateSettings } from "../src/settings/store";
import { canopySwatch } from "../src/theme/palette";
import { genusCss, OTHER_GENUS_ID } from "../src/tree-cover/genus";
import {
  getEnabledGenera,
  setAllGenera,
  subscribeGenusFilter,
  toggleGenus,
} from "../src/tree-cover/genus-filter";
import manifest from "../src/tree-cover/manifest.json";
import { useCity } from "./city-context";
import { fromStore } from "./external-store.svelte";
import Icon from "./icon.svelte";
import { LEGEND_GRID } from "./legend-grid";
import { useMapTheme } from "./use-map-theme.svelte";
import { useSettings } from "./use-settings.svelte";

const TITLE =
  "text-[11px] font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400";
const ACTION =
  "text-[11px] font-medium uppercase tracking-wide text-slate-500 transition dark:text-slate-400";

// Swatches use the categorical tile palette. Rows toggle a genus for both tiles and dots.
const active = useCity();
const genus = $derived(
  manifest.cities.find((city) => city.id === active().id)?.field.genus,
);
const enabled = fromStore(subscribeGenusFilter, getEnabledGenera);
const stored = useSettings();
const theme = useMapTheme();
const collapsed = $derived(stored.current.genusCollapsed);

const rows = $derived.by(() => {
  if (!genus) {
    return []; // older manifest without the genus source
  }
  const listed = genus.table.map((entry, id) => ({ id, common: entry.common }));
  listed.push({ id: OTHER_GENUS_ID, common: "Other / unmapped" });
  return listed;
});

const anyOn = $derived(enabled.current.size > 0);
</script>

{#snippet arrow(
  icon: IconData,
)}
  <Icon
    {icon}
    class="h-3 w-3 shrink-0 text-slate-500 dark:text-slate-400"
    aria-hidden="true"
  />
{/snippet}

{#if genus}
  <div
    class="max-w-full rounded-2xl bg-white/85 px-3 py-2.5 shadow-lg ring-1 ring-black/5 backdrop-blur-md dark:bg-slate-800/80 dark:ring-white/10"
  >
    <div
      class={`flex min-w-0 items-center justify-between gap-3 px-1 ${collapsed ? "" : "mb-1.5"}`}
    >
      <!-- One button in both states, so folding keeps the focus; folded, it takes taps over the whole card. -->
      <button
        type="button"
        onclick={() => updateSettings({ genusCollapsed: !collapsed })}
        aria-label="Genus colors"
        aria-expanded={!collapsed}
        class={`relative flex min-w-0 flex-1 items-center gap-2 text-left before:absolute ${
          collapsed
            ? "before:-inset-x-4 before:-inset-y-2.5"
            : "before:-left-1 before:right-0 before:-inset-y-1.5"
        }`}
      >
        {#if collapsed}
          <!-- The square and the word stand in the columns of the squares and names above. -->
          <span
            class="h-3 w-3 shrink-0 rounded-sm ring-1 ring-black/10 dark:ring-white/10"
            style="background-color: {canopySwatch(theme.current)}"
            aria-hidden="true"
          ></span>
          <span class={`truncate ${TITLE}`}>Trees</span>
          {@render arrow(FiChevronRight)}
          <span class={`ml-auto shrink-0 ${ACTION}`}>By genus</span>
        {:else}
          {@render arrow(FiChevronDown)}
          <span class={`truncate ${TITLE}`}>Genus canopy</span>
        {/if}
      </button>
      {#if !collapsed}
        <button
          type="button"
          onclick={() => setAllGenera(!anyOn)}
          class={`shrink-0 hover:text-slate-600 dark:hover:text-slate-300 ${ACTION}`}
        >
          {anyOn ? "Clear" : "All"}
        </button>
      {/if}
    </div>
    {#if !collapsed}
      <ul class={`${LEGEND_GRID} gap-y-0.5`}>
        {#each rows as row (row.id)}
          <li>
            <button
              type="button"
              onclick={() => toggleGenus(row.id)}
              aria-pressed={enabled.current.has(row.id)}
              class={`flex w-full items-center gap-2 rounded-md px-1 py-0.5 text-left text-xs transition hover:bg-black/5 dark:hover:bg-white/10 ${
                enabled.current.has(row.id) ? "" : "opacity-40"
              }`}
            >
              <span
                class="h-3 w-3 shrink-0 rounded-sm ring-1 ring-black/10 dark:ring-white/10"
                style="background-color: {genusCss(row.id)}"
                aria-hidden="true"
              ></span>
              <span class="line-clamp-2 text-slate-700 dark:text-slate-200">
                {row.common}
              </span>
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  </div>
{/if}
