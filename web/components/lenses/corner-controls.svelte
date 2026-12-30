<script lang="ts">
import { FiChevronDown, FiChevronUp, FiX } from "../../src/icons/glyphs";
import Icon from "../icon.svelte";

interface Props {
  onClose: () => void;
  onToggleMinimize: (() => void) | null;
  minimized: boolean;
}

// The trip card's top-right corner: Minimize, then Close outermost, never moving between states.
const { onClose, onToggleMinimize, minimized }: Props = $props();

const BUTTON =
  "relative grid h-8 place-items-center rounded-full text-slate-500 transition before:absolute hover:text-slate-700 dark:text-slate-300 dark:hover:text-white";
// Tap areas grow upward only, off the switches below.
const PAIRED = "w-10 before:inset-x-0 before:-top-3 before:bottom-0";
const ALONE = "w-8 before:-inset-1.5";

const minimizeLabel = $derived(
  minimized ? "Expand directions" : "Minimize directions",
);
</script>

<div
  class="absolute right-0 top-0 z-10 flex h-8 -translate-y-[60%] translate-x-2 items-center rounded-full bg-white shadow-md ring-1 ring-black/5 dark:bg-slate-700 dark:ring-white/10"
>
  {#if onToggleMinimize}
    <button
      type="button"
      onclick={onToggleMinimize}
      aria-label={minimizeLabel}
      title={minimizeLabel}
      class={`${BUTTON} ${PAIRED}`}
    >
      <Icon
        icon={minimized ? FiChevronUp : FiChevronDown}
        class="h-[18px] w-[18px]"
        aria-hidden="true"
      />
    </button>
  {/if}
  <button
    type="button"
    onclick={onClose}
    aria-label="Close directions"
    title="Close directions"
    class={`${BUTTON} ${onToggleMinimize ? PAIRED : ALONE}`}
  >
    <Icon icon={FiX} class="h-[18px] w-[18px]" aria-hidden="true" />
  </button>
</div>
