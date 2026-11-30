<script lang="ts">
// Linked from nowhere and left out of the sitemap and the offline shell: only admins come here.

import { onMount } from "svelte";
import Icon from "../../../components/icon.svelte";
import PageHead from "../../../components/page-head.svelte";
import type { AuthState } from "../../../components/shell-types";
import SignInForm from "../../../components/sign-in-form.svelte";
import { describeAuthError } from "../../auth-errors";
import { refreshClaims, signOutUser, watchAuth } from "../../firebase";
import { FiLogOut, FiMapPin, FiRefreshCw } from "../../icons/glyphs";
import { EXPLORER_PAGE, LENSES_PAGE } from "../../pages";
import { pageMetadata } from "../../site";

// Whole strings, since a line break inside markup text would reach the DOM.
const ADMIN_TOOLS =
  "Signed in as an admin. On the map, the menu now has Log here, for dropping a pin where you stand, and the Feedback inbox; your pins show on the map.";
const NOT_ADMIN =
  "You're signed in, but your account doesn't have admin access yet. Ask an admin to grant you the ";
const NOT_ADMIN_END = " claim.";
const LINK = "text-brand-600 hover:underline dark:text-brand-400";
const BUTTON =
  "inline-flex items-center gap-2 rounded-xl px-3 py-2 text-sm font-medium text-slate-600 ring-1 ring-slate-200 transition hover:bg-slate-50 disabled:opacity-50 dark:text-slate-300 dark:ring-slate-700 dark:hover:bg-slate-800";

const meta = {
  ...pageMetadata({
    path: "admin",
    title: "Admin",
    description: "Sign in for Scenic Route's admins.",
  }),
  robots: "noindex, nofollow",
};

let auth = $state.raw<AuthState>({ kind: "loading" });
let refreshing = $state.raw<boolean>(false);
let checkError = $state.raw<string | null>(null);

const email = $derived(auth.kind === "signedIn" ? auth.info.user.email : null);

onMount(() =>
  watchAuth((info) => {
    auth = info ? { kind: "signedIn", info } : { kind: "signedOut" };
  }),
);

async function checkAgain(): Promise<void> {
  refreshing = true;
  checkError = null;
  try {
    await refreshClaims();
  } catch (err) {
    checkError = describeAuthError(err);
  } finally {
    refreshing = false;
  }
}
</script>

<PageHead {meta} />

<main class="mx-auto flex max-w-sm flex-col gap-6 px-5 py-16">
  <header class="flex items-center gap-3">
    <span
      class="scenic-logo-pin grid h-11 w-11 shrink-0 place-items-center rounded-2xl bg-gradient-to-br from-brand-400 to-brand-600 text-white shadow-lg"
    >
      <Icon icon={FiMapPin} class="h-5 w-5" aria-hidden="true" />
    </span>
    <div class="min-w-0">
      <h1 class="text-lg font-semibold tracking-tight">Scenic Route admin</h1>
      <p class="text-xs text-slate-500 dark:text-slate-400">
        Sign in to drop and edit pins and read feedback
      </p>
    </div>
  </header>

  {#if auth.kind === "signedOut"}
    <div class="flex flex-col">
      <SignInForm />
    </div>
  {:else if auth.kind === "signedIn"}
    <div class="flex flex-col gap-4">
      <div>
        <p
          class="text-[11px] uppercase tracking-wide text-slate-400 dark:text-slate-500"
        >
          Signed in as
        </p>
        <p
          class="mt-0.5 truncate text-sm font-medium text-slate-800 dark:text-slate-100"
        >
          {email ?? "Unknown"}
        </p>
      </div>
      {#if auth.info.admin}
        <p class="text-sm text-slate-600 dark:text-slate-300">{ADMIN_TOOLS}</p>
        <div class="flex flex-wrap gap-x-5 gap-y-2 text-sm font-medium">
          <a href={LENSES_PAGE.href} class={LINK}>Open the map</a>
          <a href={EXPLORER_PAGE.href} class={LINK}>Open the Explorer</a>
        </div>
      {:else}
        <p class="text-sm text-slate-600 dark:text-slate-300">
          {NOT_ADMIN}<code>admin</code>{NOT_ADMIN_END}
        </p>
        <button
          type="button"
          onclick={() => void checkAgain()}
          disabled={refreshing}
          class={`self-start ${BUTTON}`}
        >
          <Icon
            icon={FiRefreshCw}
            class={refreshing ? "animate-spin" : undefined}
          />Check again
        </button>
        {#if checkError}
          <div
            class="rounded-xl bg-rose-100 px-3 py-2 text-xs text-rose-800 dark:bg-rose-900/40 dark:text-rose-100"
          >
            {checkError}
          </div>
        {/if}
      {/if}
      <button
        type="button"
        onclick={() => void signOutUser()}
        class={`self-start ${BUTTON}`}
      >
        <Icon icon={FiLogOut} />Sign out
      </button>
    </div>
  {/if}
</main>
