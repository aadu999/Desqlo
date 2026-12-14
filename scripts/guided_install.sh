#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
if [ "$(id -u)" = 0 ]; then echo "Run without sudo." >&2; exit 2; fi
case "${1:-}" in
    "") exec sh site/install.sh ;;
    --from-source) shift ;;
    *) echo "Use sh scripts/guided_install.sh [--from-source]" >&2; exit 2 ;;
esac
platform=$(uname -s)
printf '1  Pair this computer with a new local gateway\n2  Join an existing gateway in the Agent app\n3  Local pair without desktop capture\nChoose [1]: '
read -r choice
case "$choice" in
    1|'') set -- ;;
    2) set -- --install-only ;;
    3) set -- --headless ;;
    *) echo "Choose 1, 2 or 3." >&2; exit 2 ;;
esac
if [ "$choice" != 2 ]; then
    name=$(hostname -s)
    printf 'Device name [%s]: ' "$name"
    read -r label
    set -- "$@" "--label=${label:-$name}"
    echo "After the build, set a private admin password. Keep this terminal open while connected."
    printf 'Restart from this checkout with python3 scripts/ubuntu_setup.py'
    if [ "$choice" = 3 ]; then printf ' --headless'; fi
    printf '\n'
fi
export PATH="$HOME/.cargo/bin:$PATH"
case "$platform" in
    Linux) sh scripts/ubuntu_install.sh "$@" ;;
    Darwin)
        py=python3
        if ! "$py" -c 'import tkinter,sys; assert sys.version_info >= (3,10) and tkinter.TkVersion >= 8.6' 2>/dev/null; then
            if ! command -v brew >/dev/null; then echo "Install Python 3.10+ with Tk 8.6 or Homebrew and retry." >&2; exit 2; fi
            brew install python@3.13 python-tk@3.13
            py="$(brew --prefix python@3.13)/bin/python3.13"
        fi
        if ! command -v cargo >/dev/null; then
            if ! command -v brew >/dev/null; then echo "Install stable Rust or Homebrew and retry." >&2; exit 2; fi
            brew install rust
        fi
        if [ "$choice" != 2 ]; then set -- --install "$@"; fi
        "$py" scripts/ubuntu_setup.py "$@" ;;
    *) exit 2 ;;
esac
if [ "$choice" = 2 ]; then
    echo "Open Desqlo Agent. Enter the trusted HTTPS gateway and its single-use pairing code."
    if [ "$platform" = Darwin ]; then open "$HOME/Applications/Desqlo Agent.app"
    else exec "$HOME/.local/bin/desqlo-agent-setup"; fi
fi
