#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/core"
case $(uname -s) in
  Darwin) ext=dylib ;;
  Linux) ext=so ;;
  *) echo "Use macOS or Linux for binding generation" >&2; exit 1 ;;
esac
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked --features bindings
for lang in swift kotlin; do
  mkdir -p "../generated/$lang"
  target/debug/bindings generate --library "target/debug/libdesqlo_mobile.$ext" \
    --language "$lang" --out-dir "../generated/$lang" --no-format
done
