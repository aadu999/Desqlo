#!/bin/sh
# Developer entry point for installing a local engine build.
set -eu
cd "$(dirname "$0")/../.."
src=target/release
mode=1
while [ "$#" -gt 0 ]; do
  case "$1" in
    --bin-dir) src=$2; shift ;;
    --agent-only) mode=$((mode+1)) ;;
    --headless) mode=$((mode+2)) ;;
    *) echo "Use --bin-dir DIR [--agent-only] [--headless]"; exit 2 ;;
  esac
  shift
done
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
mkdir "$dir/bin"
cp packaging/native/install.sh "$dir/"
if [ "$(uname)" = Darwin ]; then
  arch=$(uname -m)
  [ "$arch" != arm64 ] || arch=aarch64
  TARGETS=$arch-apple-darwin native/server-panel/build.sh
  packaging/native/bundle.sh "$src" "macos-$arch-apple-darwin" "$dir"
  tar -xzf "$dir/"*.tar.gz -C "$dir"
else
  if [ "$mode" = 1 ] || [ "$mode" = 3 ]; then cp "$src/desqlo-server" "$dir/bin/"; fi
  if [ "$mode" -ge 3 ]; then
    agent="$src/desqlo-agent-headless"
    [ -x "$agent" ] || agent="$src/desqlo-agent"
    cp "$agent" "$dir/bin/desqlo-agent-headless"
  else
    native/server-panel/build.sh
    cp "target/native/$(uname -m)-unknown-linux-gnu" "$dir/bin/desqlo-desktop"
    cp scripts/virtual-desktop.sh "$dir/bin/desqlo-virtual-desktop"
    cp "$src/desqlo-agent" "$dir/bin/"
    cp packaging/linux/icons/hicolor/256x256/apps/desqlo.png packaging/linux/icons/hicolor/256x256/apps/desqlo-server.png "$dir/"
  fi
fi
sh "$dir/install.sh" "$mode"
