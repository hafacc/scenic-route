<script lang="ts">
// Every statement here is checked against the code; a new host or a new kind of kept data changes this page.
import ProsePage from "../../../components/prose-page.svelte";
import { pageMetadata, REPO_URL, SUPPORT_EMAIL } from "../../site";

const meta = pageMetadata({
  path: "privacy",
  title: "Privacy policy",
  description:
    "The Scenic Route privacy policy: what stays on your device, and what the map asks other servers for.",
});
</script>

<ProsePage {meta} title="Scenic Route privacy policy">
  <p>
    Scenic Route is made by hafa.cc. This policy covers the website
    scenic.hafa.cc and the Scenic Route apps for iPhone and Android. Updated
    December 30, 2026.
  </p>

  <h2>What we collect</h2>
  <p>
    Nothing about you. There are no ads, analytics or crash reports, and you
    don't need an account. Your location, searches, routes, settings and walk
    history stay on your device.
  </p>

  <h2>Location</h2>
  <p>
    Your location shows as a dot on the map and keeps open directions up to
    date, in the apps with the screen locked too. It is used on your device and
    is never sent to us or to the servers below.
  </p>

  <h2>Walk history</h2>
  <p>
    If you turn on “Remember where I walk”, Scenic Route collects location data
    to remember the streets you walk. In the apps, if you also allow location
    all the time, it does this even when the app is closed or not in use, and
    then only while your phone senses you walking, which it learns from the
    phone's motion and physical activity sensing. The website remembers walks
    only while it is open.
  </p>
  <p>
    The streets are kept on your device alone, so a route can prefer familiar
    streets or new ones. They are never synced, sent or shared, and the apps
    leave them out of backups. The apps drop a street you haven't walked again
    for six months; on the website a street fades until it is dropped. “Forget
    my walks” in Settings erases them all at once, and turning the switch off
    stops remembering.
  </p>

  <h2>What your device asks other servers for</h2>
  <ul class="mt-3 list-disc space-y-2 pl-5">
    <li>The website itself, from GitHub Pages.</li>
    <li>
      Map data, from our storage at data.scenic.hafa.cc, hosted by Cloudflare.
    </li>
    <li>The map background, from Protomaps (api.protomaps.com).</li>
    <li>
      The hourly wind forecast for a few fixed points in each region, from the
      US National Weather Service (api.weather.gov).
    </li>
  </ul>
  <p>
    These hosts see ordinary web requests: your IP address, the browser or app
    asking, and which file or piece of the map was asked for, which shows
    roughly the area you are looking at. The requests don't carry your location,
    your searches or your routes. Searching and planning routes happen on your
    device. What the hosts do with the requests they receive is up to their own
    policies.
  </p>

  <h2>Links you open or share</h2>
  <p>
    Opening a route in Google Maps sends that route to Google, and Feedback
    opens GitHub, each under its own policy. A link you share holds the view it
    was made from, with your route's start and destination if one is open, so
    anyone you give it to can see them.
  </p>

  <h2>Deleting your data</h2>
  <p>
    Removing the app, or clearing the site's data in your browser, removes
    everything Scenic Route keeps on your device. The website once let people
    sign in to sync their settings. If you did, write to us and we will delete
    the settings saved with your account.
  </p>

  <h2>Children</h2>
  <p>Scenic Route is not directed at children.</p>

  <h2>Contact</h2>
  <p>
    <a href="mailto:{SUPPORT_EMAIL}">{SUPPORT_EMAIL}</a>. The source code is
    public at
    <a href={REPO_URL}>github.com/hafacc/scenic-route</a>.
  </p>
</ProsePage>
