<script lang="ts">
import type { Snippet } from "svelte";
import { ABOUT_PAGE, LENSES_PAGE } from "../src/pages";
import type { PageMeta } from "../src/site";
import PageHead from "./page-head.svelte";

interface ProsePageProps {
  meta: PageMeta;
  title: string;
  children: Snippet;
}

const { meta, title, children }: ProsePageProps = $props();
</script>

<PageHead {meta} />

<!-- A page of plain words that both stores link to, readable without JavaScript. -->
<main
  class="mx-auto max-w-2xl px-5 py-10 leading-relaxed text-slate-600 md:py-16 dark:text-slate-300 [&_a]:text-brand-600 [&_a]:underline [&_a]:underline-offset-2 dark:[&_a]:text-brand-400 [&_h2]:mt-8 [&_h2]:text-lg [&_h2]:font-semibold [&_h2]:tracking-tight [&_h2]:text-slate-900 dark:[&_h2]:text-slate-100 [&_p]:mt-3"
>
  <h1
    class="text-2xl font-semibold tracking-tight text-slate-900 md:text-3xl dark:text-slate-100"
  >
    {title}
  </h1>
  {@render children()}
  <!-- Relative to the page, which sits at the site root. -->
  <nav
    class="mt-10 flex flex-wrap gap-x-5 gap-y-2 border-t border-slate-200/60 pt-5 text-sm font-medium dark:border-slate-700/60"
  >
    <a href={LENSES_PAGE.href}>Open the map</a>
    <a href={ABOUT_PAGE.href}>About Scenic Route</a>
  </nav>
</main>
