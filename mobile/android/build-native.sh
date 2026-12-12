#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
: "${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME to the installed Android NDK directory}"
./bindings.sh
cd core
cargo ndk -t arm64-v8a -t x86_64 --platform 26 -o ../generated/jni build --locked --release --lib
