<script lang="ts">
import { describeAuthError } from "../src/auth-errors";
import { sendPasswordReset, signIn } from "../src/firebase";
import { FiLogIn } from "../src/icons/glyphs";
import Icon from "./icon.svelte";

let email = $state.raw<string>("");
let password = $state.raw<string>("");
let error = $state.raw<string | null>(null);
let info = $state.raw<string | null>(null);
let isBusy = $state.raw<boolean>(false);
let isResetting = $state.raw<boolean>(false);

const submit = async (event: SubmitEvent) => {
  event.preventDefault();
  error = null;
  info = null;
  isBusy = true;
  try {
    // The page's auth watcher takes it from here, and this form goes away.
    await signIn(email, password);
  } catch (err) {
    error = describeAuthError(err);
    isBusy = false;
  }
};

const handleReset = async () => {
  error = null;
  info = null;
  if (!email) {
    error = "Enter your email first, then tap reset.";
    return;
  }
  isResetting = true;
  try {
    await sendPasswordReset(email);
    // Firebase hides whether the email exists, so show the same message either way.
    info = `If an account exists for ${email}, a reset link is on its way.`;
  } catch (err) {
    error = describeAuthError(err);
  } finally {
    isResetting = false;
  }
};
</script>

<form onsubmit={submit} class="flex flex-col gap-3">
  <label class="flex shrink-0 flex-col gap-1 text-sm">
    <span class="font-medium text-slate-600 dark:text-slate-300">Email</span>
    <!-- 16px on a phone: iOS Safari zooms the page on a focused control with smaller text. -->
    <input
      type="email"
      required
      autocomplete="email"
      bind:value={email}
      class="rounded-xl border border-slate-200 bg-slate-50 px-3 py-2.5 text-base outline-none transition focus:border-brand-400 focus:bg-white focus:ring-2 focus:ring-brand-100 dark:border-slate-700 dark:bg-slate-900 dark:focus:border-brand-500 dark:focus:bg-slate-900 dark:focus:ring-brand-500/20 md:text-sm"
    >
  </label>
  <label class="flex shrink-0 flex-col gap-1 text-sm">
    <span class="font-medium text-slate-600 dark:text-slate-300">
      Password
    </span>
    <input
      type="password"
      required
      autocomplete="current-password"
      bind:value={password}
      class="rounded-xl border border-slate-200 bg-slate-50 px-3 py-2.5 text-base outline-none transition focus:border-brand-400 focus:bg-white focus:ring-2 focus:ring-brand-100 dark:border-slate-700 dark:bg-slate-900 dark:focus:border-brand-500 dark:focus:bg-slate-900 dark:focus:ring-brand-500/20 md:text-sm"
    >
  </label>
  {#if error}
    <div
      class="rounded-xl bg-rose-100 px-3 py-2 text-xs text-rose-800 dark:bg-rose-900/40 dark:text-rose-100"
    >
      {error}
    </div>
  {/if}
  {#if info}
    <div
      class="rounded-xl bg-emerald-100 px-3 py-2 text-xs text-emerald-800 dark:bg-emerald-900/40 dark:text-emerald-100"
    >
      {info}
    </div>
  {/if}
  <button
    type="submit"
    disabled={isBusy}
    class="mt-2 inline-flex shrink-0 items-center justify-center gap-2 rounded-xl bg-gradient-to-br from-brand-500 to-brand-600 px-4 py-2.5 text-sm font-semibold text-white shadow-sm transition hover:from-brand-600 hover:to-brand-700 disabled:opacity-50"
  >
    <Icon icon={FiLogIn} />Sign in
  </button>
</form>
<button
  type="button"
  onclick={handleReset}
  disabled={isResetting}
  class="mt-4 shrink-0 self-start text-xs text-slate-500 underline-offset-2 hover:text-brand-600 hover:underline disabled:opacity-50 dark:text-slate-400 dark:hover:text-brand-400"
>
  {isResetting ? "Sending reset link…" : "Forgot password?"}
</button>
<p class="mt-4 shrink-0 text-[11px] text-slate-400 dark:text-slate-500">
  Accounts are created by an admin.
</p>
