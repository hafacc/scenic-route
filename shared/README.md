# shared

Contracts between the web app (`web/`) and the native apps: data only, no code the apps link.

Everything under `fixtures/` is generated from the web's TypeScript sources. Do not edit it by hand;
change the source and re-run the script that writes it, then commit both together.

| file | what it is | written by |
| --- | --- | --- |
| `data-generation.json` | The data generation: one integer, bumped by hand in the same commit as any change that would make an existing reader misread a data file. `web/scripts/r2-deploy.ts finish` publishes `live/data-<generation>.json` for it. | hand |
| `fixtures/lenses.json` | The lenses, their weights, the weights the router gets for each, and the sun, hills, familiar and ferry switches. | `web/scripts/export-shared.ts` |
| `fixtures/factors.json` | The routing cost factors: each one's scale, the overlay its region must offer, and the face and chip rule the lens route cards give its share. | `web/scripts/export-shared.ts` |
| `fixtures/overlays.json` | The name and swatch of every layer a lens or its extras show, for the apps' lens key. | `web/scripts/export-shared.ts` |
| `fixtures/cities.json` | The regions: bounds, time zone, layers, and the factors each can answer before its graph loads. | `web/scripts/export-shared.ts` |
| `fixtures/url-state.json` | Share links: hashes and the state the web reads from them, states and the hash it writes. | `web/scripts/export-url-state.ts` (via `export-shared.ts`) |
| `fixtures/walks.json` | The walk matcher's constants, small graphs, fix sequences with what the tracker and gap filler count, and the familiarity decay. | `web/scripts/export-walks.ts` (via `export-shared.ts`) |
| `fixtures/routes/<city>.json` | Golden routes: the core's router over 300 seeded trips per region, for every lens the region offers. | `web/scripts/golden-routes.ts` |
| `fixtures/routes/<city>.plans.json` | The rest of the worker's answers over the same trips: sun and shade, walk familiarity, the pollen wind lean, full plans with their directions and Google pins, the route cache and drags. | `web/scripts/golden-plans.ts` (via `golden-routes.ts`) |

From `web/`, `bun run export-shared` rewrites every fixture but the golden routes. CI runs it and fails
if anything under `shared/` changes.

## Golden routes

These are regression fixtures of the Rust core (`crates/core`). They were first written by the web's
TypeScript router, which the core was ported from; the web now runs the core itself, through its
WebAssembly build (`crates/wasm`), and the script below writes them through that same build. A change
to the core that moves a route is a regeneration, committed with the change. The core's routing math
comes from the `libm` crate on every target, so the native and WebAssembly builds route alike to the
last bit; directions keep the platform's math, since they are checked against the web's TypeScript
directions, which the page still builds.

CI cannot regenerate these: they need the full routing graphs. Regenerate them locally, from `web/`:

```sh
bun run pull-feeds sheds ferry-schedule transit-schedule pollen  # skip if public/ already has them
bun run golden-routes            # all regions, about three minutes; or: bun run golden-routes nyc
bun run golden-routes --check    # compares with the committed files instead of writing them
```

It reads `web/public/routing/<city>.bin` and the feeds beside it as they are on disk; it never
builds tiles or pulls LFS. Every trip departs on 2027-04-21 local time (inside the open-ended
timetables, and in pollen season), at one of four fixed times. Each file records the graph's
`hash` and `keyHash` and the sha256 of every file the run read, so a rebuilt graph or a new
timetable, shed or pollen feed shows as a changed input. A route's `steps` are edge indices into that
exact graph, `-(edge + 1)` for an edge walked from b to a; `cost` is the router's priced seconds.

`crates/core/tests/golden.rs` replans every trip with the native core and checks the edge sequence
and cost; it skips a region whose recorded inputs are missing or changed on this machine.
`web/tests/golden-core.test.ts` does the same through the WebAssembly build.

`<city>.plans.json` holds what the best routes leave out, over subsets of the same trips:

- `shade`, `familiarRoutes`: the search with the sun or shade toggle (reading the shade bins under
  `routing/shade/`), and with a fixed synthetic walk history (`familiar`: durable key, weight and
  epoch ms per edge, decayed to `familiar.now`) for and against familiar streets.
- `plans`: the worker's whole answer to a plan request for one variant each (`variants` holds their
  weights): every card's result (steps, the path's vertex count, ends and sums of offsets from its
  first vertex, or the whole path for the first few, rides, boats and factor shares), its score and
  color, its directions with the landmarks and art it passes, and its Google Maps pins.
- `windPlans`: the Pollen lens leaned by the fixed `winds` (from-degrees and m/s for the departure's
  hour and the next two), reading the z14 `tiles/pollen-field/` tiles (lossless WebP, decoded with
  libwebp's `dwebp`, which must be on the path); the first trip is planned twice, the second time
  from the first's kept rows.
- `routeCache`: the route answer as one slider moves, a gate flips and the cache is reset;
  `changed` is what the worker reports.
- `drags`: a destination drag rooted at the start and a start drag rooted at the destination (with
  the sun toggle, so the solver runs the sun back), three frames each.

`crates/core/tests/golden_plans.rs` replays the plan file in the script's order with the Rust core,
and `golden_directions.rs` rebuilds each card from its steps and checks its directions. Both hold
every float to 1e-9 relative and every string and step sequence exactly; the plan test would also
accept a card whose time is within 0.1% where the steps differ, but none does.
