#!/bin/sh
# Xcode Cloud runs this after cloning. It has no Rust, so this installs rustup and builds the
# core's xcframework and Swift bindings, which the AppCore package needs and git does not hold.
# It only archives releases; .github/workflows/apple.yml runs the tests.
set -eu

cd "$CI_PRIMARY_REPOSITORY_PATH"

curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs |
  sh -s -- -y --profile minimal --default-toolchain none
. "$HOME/.cargo/env"

# the toolchain rust-toolchain.toml pins, then the iOS targets beside it
rustup toolchain install
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
apple/scripts/build-xcframework.sh || {
  echo "error: the Rust core's xcframework did not build." >&2
  exit 1
}
