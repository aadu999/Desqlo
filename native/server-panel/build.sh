#!/bin/sh
# Build a dependency-free Rust controller and the OS-specific widget adapter.
set -eu
cd "$(dirname "$0")"
out=${OUT_DIR:-../../target/panel}
mkdir -p "$out"
build() {
    rustc --edition=2024 -C opt-level=z -C lto -C panic=abort -C strip=symbols \
        --target "$target" -C link-arg="$out/$target.o" main.rs -o "$out/$target" "$@"
}
case "$(uname)" in
 Darwin)
    for arch in ${ARCHS:-x86_64 aarch64}; do
        target=$arch-apple-darwin
        case $arch in aarch64) cpu=arm64 ;; *) cpu=$arch ;; esac
        export MACOSX_DEPLOYMENT_TARGET=11.0
        clang -fobjc-arc -Os -arch "$cpu" -c panel.m -o "$out/$target.o"
        build -l framework=Cocoa -l objc
        codesign --force --sign - "$out/$target"
    done ;;
 Linux)
    for arch in ${ARCHS:-$(uname -m)}; do
        target=$arch-unknown-linux-gnu
        cc=$arch-linux-gnu-gcc
        # Cross-builds use the target libc headers, never the host's gnu/stubs.h.
        flags=$(pkg-config --cflags gtk+-3.0 | sed "s|-I/usr/include/$(uname -m)-linux-gnu | |g")
        "$cc" -Os $flags -c panel.c -o "$out/$target.o"
        build -C linker="$cc" -C link-arg=-l:libgtk-3.so.0 -C link-arg=-l:libgobject-2.0.so.0 -C link-arg=-l:libglib-2.0.so.0
    done ;;
 *) exit 2 ;;
esac
