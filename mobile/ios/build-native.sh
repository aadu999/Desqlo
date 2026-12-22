#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
./bindings.sh
# Match the SwiftUI deployment baseline for both Rust slices.
export IPHONEOS_DEPLOYMENT_TARGET=16.0
export CARGO_TARGET_DIR="$PWD/core/target"
mkdir -p generated/headers
cp generated/swift/DesqloCoreFFI.h generated/headers/
cp generated/swift/DesqloCoreFFI.modulemap generated/headers/module.modulemap
args=()
simulator=aarch64-apple-ios-sim
if [[ "$(uname -m)" == x86_64 ]]; then simulator=x86_64-apple-ios; fi
for target in aarch64-apple-ios "$simulator"; do
  cargo build --manifest-path core/Cargo.toml --locked --release --lib --target "$target"
  args+=(-library "$CARGO_TARGET_DIR/$target/release/libdesqlo_mobile.a" -headers "$PWD/generated/headers")
done
rm -rf generated/DesqloCoreFFI.xcframework
xcodebuild -create-xcframework "${args[@]}" -output generated/DesqloCoreFFI.xcframework
cd ios
xcodegen generate
