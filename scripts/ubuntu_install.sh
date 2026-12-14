#!/bin/sh
# First installation from a reviewed checkout. Only APT runs as root.
set -eu
cd "$(dirname "$0")/.."
if [ "$(id -u)" -eq 0 ]; then
    echo "Run as your desktop user, without sudo." >&2
    exit 2
fi
. /etc/os-release
if [ "$ID" != ubuntu ] || [ "$VERSION_ID" != 24.04 ]; then
    echo "This dependency installer targets Ubuntu 24.04. See docs/ubuntu.md for other builds." >&2
    exit 2
fi
desktop=yes
for opt in "$@"; do
    case "$opt" in
        --headless) desktop=no ;;
        --check|--bin-dir*|--install|-h|--help) exec python3 scripts/ubuntu_setup.py "$@" ;;
    esac
done
python3 scripts/ubuntu_setup.py --check "$@"
if [ "$desktop" = yes ] && [ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
    echo "Open a graphical terminal or use --headless." >&2
    exit 2
fi
packages="ca-certificates build-essential pkg-config cmake clang libclang-dev python3-tk python3-qrcode procps"
if [ "$desktop" = yes ]; then
    packages="$packages libpipewire-0.3-dev libspa-0.2-dev libxkbcommon-dev libdbus-1-dev xclip wl-clipboard"
fi
if ! command -v rustup >/dev/null && ! command -v cargo >/dev/null; then
    packages="$packages rustup"
fi
sudo apt-get update
# Refuse to remove existing packages to satisfy a toolchain conflict.
sudo apt-get install -y --no-remove --no-install-recommends $packages
if command -v rustup >/dev/null; then
    rustup toolchain install stable --profile minimal
    export RUSTUP_TOOLCHAIN=stable
fi
cargo --version
exec python3 scripts/ubuntu_setup.py --install "$@"
