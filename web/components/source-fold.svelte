<script lang="ts">
import type { Snippet } from "svelte";
import { FiChevronRight } from "../src/icons/glyphs";
import Icon from "./icon.svelte";

interface Props {
  label: string;
  children: Snippet;
}

const { label, children }: Props = $props();
</script>

<!-- A region's row of data sources, closed until opened and then open until closed by hand. -->
<details class="group">
  <summary
    class="flex cursor-pointer list-none items-center justify-between gap-2 py-2 text-sm font-medium text-slate-700 dark:text-slate-200 [&::-webkit-details-marker]:hidden"
  >
    {label}
    <Icon
      icon={FiChevronRight}
      class="shrink-0 text-slate-400 transition-transform group-open:rotate-90 motion-reduce:transition-none dark:text-slate-500"
      aria-hidden="true"
    />
  </summary>
  {@render children()}
</details>
