<script lang="ts">
import { PiTrainSimpleFill } from "../../src/icons/glyphs";
import Icon from "../icon.svelte";

interface Props {
  onRetry: () => void;
}

// Shown only while no subway timetable has loaded at all; one already loaded plans on quietly.
const { onRetry }: Props = $props();
</script>

<div
  role="status"
  class="flex shrink-0 items-center gap-2 rounded-xl border border-amber-300 bg-amber-50 px-3 py-2 text-xs text-amber-900 dark:border-amber-700/70 dark:bg-amber-950/60 dark:text-amber-100"
>
  <Icon
    icon={PiTrainSimpleFill}
    class="h-3.5 w-3.5 shrink-0"
    aria-hidden="true"
  />
  <span class="min-w-0 flex-1"
    >Subway times didn't load, so these routes leave out the subway.</span
  >
  <button
    type="button"
    onclick={onRetry}
    class="shrink-0 rounded-md px-1.5 py-1 font-semibold text-amber-800 transition hover:bg-amber-100 focus:outline-none focus-visible:ring-2 focus-visible:ring-amber-500 dark:text-amber-300 dark:hover:bg-amber-900/60"
  >
    Try again
  </button>
</div>
