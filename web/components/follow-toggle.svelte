<script lang="ts">
import { FiNavigation } from "../src/icons/glyphs";
import Icon from "./icon.svelte";

interface FollowToggleProps {
  active: boolean;
  // On a phone, the first of the toolbar's column rather than alone in the other corner.
  stacked: boolean;
  onToggle: () => void;
}

const { active, stacked, onToggle }: FollowToggleProps = $props();

// A phone on its side has no height for a column, so there it leads the toolbar's row.
const STACKED = "max-md:right-3 max-md:landscape:right-[9.75rem] md:left-3";
</script>

<button
  type="button"
  onclick={onToggle}
  aria-pressed={active}
  aria-label={active ? "Following your location" : "Follow your location"}
  title={active ? "Following your location" : "Follow your location"}
  class={`${stacked ? STACKED : "left-3"} absolute top-3 z-[1000] grid h-10 w-10 place-items-center rounded-full bg-white/85 shadow-lg ring-1 ring-black/5 backdrop-blur-md transition hover:bg-white dark:bg-slate-800/80 dark:ring-white/10 dark:hover:bg-slate-800`}
>
  <Icon
    icon={FiNavigation}
    class={active
      ? "h-4 w-4 fill-current text-brand-600 dark:text-brand-400"
      : "h-4 w-4 text-slate-500 dark:text-slate-400"}
    aria-hidden="true"
  />
</button>
