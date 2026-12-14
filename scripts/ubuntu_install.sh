#!/bin/sh
# First installation from a reviewed checkout. Only APT runs as root.
set -eu
cd "$(dirname "$0")/.."
if [ "$(id -u)" -eq 0 ]; then
    echo "Run as your desktop user, without sudo." >&2
    exit 2
fi
. /etc/os-release
case "$ID" in
    ubuntu) minimum=22.04 ;;
    debian|raspbian) minimum=12 ;;
    *) echo "Use Ubuntu, Debian or Raspberry Pi OS." >&2; exit 2 ;;
esac
if ! dpkg --compare-versions "$VERSION_ID" ge "$minimum"; then
    echo "This dependency installer requires Ubuntu 22.04+ or Debian 12+. See docs/ubuntu.md for other builds." >&2
    exit 2
fi
desktop=yes
mode=--install
for opt in "$@"; do
    case "$opt" in
        --install-only) mode= ;;
        --headless) desktop=no ;;
        --check|--bin-dir*|--install|-h|--help) exec python3 scripts/ubuntu_setup.py "$@" ;;
    esac
done
if [ -n "$mode" ]; then python3 scripts/ubuntu_setup.py --check "$@"; fi
if [ "$desktop" = yes ] && [ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
    echo "Open a graphical terminal or use --headless." >&2
    exit 2
fi
packages="ca-certificates build-essential pkg-config cmake clang libclang-dev python3-tk python3-qrcode procps"
if [ "$desktop" = yes ]; then
    packages="$packages libxkbcommon-dev libdbus-1-dev xclip"
    if [ "$VERSION_ID" != 22.04 ]; then
        packages="$packages libpipewire-0.3-dev libspa-0.2-dev wl-clipboard"
    fi
fi
if ! command -v rustup >/dev/null && ! command -v cargo >/dev/null; then
    if [ "$VERSION_ID" = 22.04 ] || [ "$ID" != ubuntu ]; then
        packages="$packages curl"
    else
        packages="$packages rustup"
    fi
fi
sudo apt-get update
# Refuse to remove existing packages to satisfy a toolchain conflict.
sudo apt-get install -y --no-remove --no-install-recommends $packages
if ! command -v cargo >/dev/null && ! command -v rustup >/dev/null; then
    case "$(uname -m)" in
        x86_64|aarch64) triple="$(uname -m)-unknown-linux-gnu" ;;
        *) echo "Install stable Rust for this architecture first." >&2; exit 2 ;;
    esac
    url="https://static.rust-lang.org/rustup/dist/$triple/rustup-init"
    tmp=$(mktemp -d)
    trap 'rm -f "$tmp/rustup-init" "$tmp/rustup-init.sha256"; rmdir "$tmp"' EXIT
    (
        cd "$tmp"
        curl --proto '=https' --tlsv1.2 -fsS "$url" -o rustup-init
        curl --proto '=https' --tlsv1.2 -fsS "$url.sha256" -o rustup-init.sha256
        sha256sum --check rustup-init.sha256
        chmod 700 rustup-init
        ./rustup-init -y --profile minimal --no-modify-path
    )
    export PATH="$HOME/.cargo/bin:$PATH"
    rm -f "$tmp/rustup-init" "$tmp/rustup-init.sha256"
    rmdir "$tmp"
    trap - EXIT
fi
if command -v rustup >/dev/null; then
    rustup toolchain install stable --profile minimal
    export RUSTUP_TOOLCHAIN=stable
fi
cargo --version
exec python3 scripts/ubuntu_setup.py $mode "$@"
