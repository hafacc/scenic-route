# Scenic Route

Nicer ways to walk across New York and the Bay Area. The map is the app: it
opens at `/` for everyone and routes on foot, biasing the path toward tree
cover, sun or shade, landmarks, public art, nice commercial streets and
ferries — and away from highways.

## Using it

- Tap the **layers** button to toggle overlays like tree canopy or building
  shade, and drag the **clock** to see how shade shifts through the day.
- Open **Directions**, set a start and destination, then open the sliders to
  bias the route toward what you care about — the summary reports how much of
  each the route picks up.
- **Drag** either endpoint on the map to nudge the route, and drop it to lock
  the new point in.

Admins sign in at the unlinked `/admin` page, which adds Firebase-backed pins:
drop them at your location and attach freeform notes.
Settings stay on the device; there is no account for anyone else.

## Development

The routing core is Rust built to WebAssembly, so dev, lint and export need the Rust toolchain,
its `wasm32-unknown-unknown` target and the wasm-bindgen CLI at the version `crates/wasm` pins.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.131 --locked
cd web
bun install
bun run dev      # http://localhost:5173
bun run lint     # svelte-check + biome
bun run export   # static export to web/out; `bun start` serves it with web/public/ on :4173
```

The iPhone app is in `apple/`. It needs XcodeGen, the iOS Rust targets and the Rust core built as
an xcframework, which git does not hold:

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
cd apple
scripts/build-xcframework.sh   # PROFILE=dev builds faster; the default, release, is what ships
xcodegen generate              # after editing project.yml; commit Scenic.xcodeproj, Xcode Cloud archives it
swift format lint --recursive --strict App Tests UITests AppCore/Package.swift AppCore/Sources/AppCore/*.swift
xcodebuild test -project Scenic.xcodeproj -scheme Scenic -destination 'platform=iOS Simulator,name=iPhone 17' CODE_SIGNING_ALLOWED=NO
```

## Firebase

Configuration is hard-coded in `web/src/firebase.ts` (no env files). See
[`web/firestore.rules`](./web/firestore.rules) for the security rules to deploy
alongside the database. Setup instructions live in the project notes.

Settings once synced to a `settings` collection for anyone signed in. Nothing
reads it now; `bun run delete-synced-settings` deletes it (needs
`web/service-account.json`, like `bun run set-admin`). It has not been run.
