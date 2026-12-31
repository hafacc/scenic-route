<script lang="ts">
import ProsePage from "../../../components/prose-page.svelte";
import { CITIES, citiesInSentence } from "../../cities";
import { PRIVACY_PAGE } from "../../pages";
import { pageMetadata, REPO_URL, SUPPORT_EMAIL } from "../../site";

const meta = pageMetadata({
  path: "support",
  title: "Support",
  description:
    "How to reach the people who make Scenic Route, and answers to common questions.",
});
</script>

<ProsePage {meta} title="Scenic Route support">
  <p>
    Questions and problems:
    <a href="mailto:{SUPPORT_EMAIL}">{SUPPORT_EMAIL}</a>. Bugs and requests can
    also go to
    <a href="{REPO_URL}/issues">github.com/hafacc/scenic-route/issues</a>.
    Scenic Route is made by hafa.cc.
  </p>

  <h2>Where does it work?</h2>
  <p>In {citiesInSentence(CITIES)}. Pick one under Region in the menu.</p>

  <h2>Why is a lens missing?</h2>
  <p>
    A lens is offered only where the region publishes the data it needs, and
    Pollen only while trees are in flower.
  </p>

  <h2>How do I erase my walk history?</h2>
  <p>
    Open Settings from the menu and choose “Forget my walks”. Your walks are
    kept on your device alone; the
    <a href={PRIVACY_PAGE.href}>{PRIVACY_PAGE.label.toLowerCase()}</a> says
    more.
  </p>
</ProsePage>
