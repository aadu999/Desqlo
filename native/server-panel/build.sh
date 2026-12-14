#!/bin/sh
set -eu
cd "$(dirname "$0")"
case "$(uname)" in
 Darwin) targets=${TARGETS:-"x86_64-apple-darwin aarch64-apple-darwin"}; export MACOSX_DEPLOYMENT_TARGET=11.0 ;;
 Linux) targets=${TARGETS:-"$(uname -m)-unknown-linux-gnu"};export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc ;;
 *) exit 2 ;;
esac
out=${OUT_DIR:-../../target/native}
mkdir -p "$out"
for target in $targets; do
  cargo build --release --locked --target "$target"
  cp "${CARGO_TARGET_DIR:-target}/$target/release/desqlo-desktop" "$out/$target"
  if [ "$(uname)" = Darwin ]; then codesign --force --sign - "$out/$target"; fi
done
