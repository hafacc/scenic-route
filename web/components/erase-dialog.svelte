<script lang="ts">
import { onMount } from "svelte";
import Sheet from "./sheet.svelte";

// Asks before something kept is erased; `erase` names the button that does.
interface Props {
  title: string;
  body: string;
  erase: string;
  onErase: () => void;
  onClose: () => void;
}

const { title, body, erase, onErase, onClose }: Props = $props();

const titleId = $props.id();

let cancel: HTMLButtonElement | null = null;

onMount(() => {
  const asked = document.activeElement;
  cancel?.focus();
  return () => {
    if (asked instanceof HTMLElement) {
      asked.focus();
    }
  };
});
</script>

<Sheet {onClose} closeLabel="Cancel" labeledBy={titleId} width="md:max-w-sm">
  <h2
    id={titleId}
    class="text-lg font-semibold text-slate-800 dark:text-slate-100"
  >
    {title}
  </h2>
  <p class="mt-1 text-sm text-slate-500 dark:text-slate-400">{body}</p>
  <div class="mt-5 flex items-center justify-end gap-2">
    <button
      bind:this={cancel}
      type="button"
      onclick={onClose}
      class="rounded-xl px-3 py-2 text-sm font-medium text-slate-600 hover:bg-slate-100 dark:text-slate-300 dark:hover:bg-slate-700"
    >
      Cancel
    </button>
    <button
      type="button"
      onclick={() => {
        onErase();
        onClose();
      }}
      class="rounded-xl bg-rose-600 px-4 py-2 text-sm font-semibold text-white shadow-sm transition hover:bg-rose-700"
    >
      {erase}
    </button>
  </div>
</Sheet>
