<script lang="ts">
import type { Snippet } from "svelte";
import type { AppPage } from "../src/pages";
import type { ShellDeck } from "./shell-types";
import Toolbar from "./toolbar.svelte";

interface ShellToolbarProps {
  shell: ShellDeck;
  // The other deck, as a menu row; neither page knows the other's URL.
  otherPage: AppPage;
  clock: boolean;
  stacked: boolean;
  controls: Snippet | null;
  composeShareUrl: () => string;
}

// The toolbar as both decks wire it to the shell; what differs between them is the props.
const {
  shell,
  otherPage,
  clock,
  stacked,
  controls,
  composeShareUrl,
}: ShellToolbarProps = $props();
</script>

<Toolbar
  auth={shell.auth}
  pinCount={shell.pinCount}
  city={shell.city}
  {otherPage}
  {clock}
  {stacked}
  {controls}
  onAbout={shell.onAbout}
  onSettings={(section) => shell.onSettings(section ?? "")}
  onLogHere={shell.onLogHere}
  logHereDisabled={shell.logHereDisabled}
  logHereBusy={shell.logHereBusy}
  logHereHint={shell.logHereHint}
  onSelectCity={shell.onSelectCity}
  {composeShareUrl}
/>
