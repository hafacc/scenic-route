#!/bin/sh
# Xcode Cloud runs this after cloning. It has no Rust, so this installs rustup and builds the
# core's xcframework and Swift bindings, which the AppCore package needs and git does not hold.
# The `tests` workflow, which .github/workflows/xcode-cloud.yml waits for, also checks the project file
# and the formatting first.
set -eu

cd "$CI_PRIMARY_REPOSITORY_PATH"

fail() {
  echo "error: $1" >&2
  exit 1
}

if [ "${CI_WORKFLOW:-}" = tests ]; then
  # pinned: each xcodegen release writes the project a little differently, so an unpinned one
  # fails the check below whenever Homebrew moves on
  version=2.49.1
  sha256=85a9fc411a8d0c1679093b9cd56f6cc4d6b360758eb8a0819cc730e10730f63b
  tools=$(mktemp -d)
  curl -fsSL "https://github.com/yonaskolb/XcodeGen/releases/download/$version/xcodegen.zip" \
    -o "$tools/xcodegen.zip" || fail "xcodegen $version could not be downloaded."
  echo "$sha256  $tools/xcodegen.zip" | shasum -a 256 -c - ||
    fail "xcodegen $version is not the file whose sha256 is pinned here."
  unzip -q "$tools/xcodegen.zip" -d "$tools" || fail "xcodegen.zip could not be unpacked."
  # Xcode Cloud builds the committed project, so it must be what project.yml generates
  (cd apple && "$tools/xcodegen/bin/xcodegen" generate) || fail "xcodegen could not read apple/project.yml."
  git diff --exit-code -- apple/Scenic.xcodeproj ||
    fail "Scenic.xcodeproj is out of date: run xcodegen generate in apple/ and commit it."
  (cd apple && swift format lint --recursive --strict App Tests UITests AppCore/Package.swift \
    AppCore/Sources/AppCore/*.swift) || fail "the Swift files are not formatted: run swift format in apple/."
  # builds faster: the workspace optimizes scenic-core in it, and nothing here ships
  export PROFILE=dev
fi

curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs |
  sh -s -- -y --profile minimal --default-toolchain none
. "$HOME/.cargo/env"

# the toolchain rust-toolchain.toml pins, then the iOS targets beside it
rustup toolchain install
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
apple/scripts/build-xcframework.sh || fail "the Rust core's xcframework did not build."
