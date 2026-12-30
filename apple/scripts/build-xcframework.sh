#!/bin/sh
# Builds the Rust core as a static library per platform, with the C header and module map the
# Swift bindings import, and the bindings themselves, generated from a host build of the same
# crate. PROFILE=dev builds faster (scenic-core is optimized in it too); release, the default, is
# for anything that ships. Builds where CARGO_TARGET_DIR points, when set.
set -eu

apple=$(cd "$(dirname "$0")/.." && pwd)
repository=$(dirname "$apple")
profile=${PROFILE:-release}
if [ "$profile" = dev ]; then profile_dir=debug; else profile_dir=$profile; fi
target_dir=${CARGO_TARGET_DIR:-$repository/target}
case $target_dir in /*) ;; *) target_dir=$repository/$target_dir ;; esac
framework=$apple/AppCore/ScenicFFI.xcframework
generated=$apple/AppCore/Sources/AppCore/Generated
staging=$apple/build
# The C the core bundles (SQLite) is built for the app's oldest iOS, not the SDK's newest.
export IPHONEOS_DEPLOYMENT_TARGET=26.0

cd "$repository"
cargo build --locked -p scenic-ffi --features bindgen
rm -rf "$staging/bindings" "$staging/headers"
"$target_dir/debug/uniffi-bindgen" generate --library "$target_dir/debug/libscenic_ffi.dylib" \
  --language swift --out-dir "$staging/bindings"
mkdir -p "$staging/headers" "$generated"
cp "$staging/bindings/ScenicFFI.h" "$staging/headers/"
cp "$staging/bindings/ScenicFFI.modulemap" "$staging/headers/module.modulemap"
cp "$staging/bindings/AppCore.swift" "$generated/ScenicFFI.swift"
cargo build --locked -p scenic-ffi --lib --profile "$profile" --target aarch64-apple-ios
cargo build --locked -p scenic-ffi --lib --profile "$profile" --target aarch64-apple-ios-sim
rm -rf "$framework"
xcodebuild -create-xcframework \
  -library "$target_dir/aarch64-apple-ios/$profile_dir/libscenic_ffi.a" -headers "$staging/headers" \
  -library "$target_dir/aarch64-apple-ios-sim/$profile_dir/libscenic_ffi.a" -headers "$staging/headers" \
  -output "$framework"
