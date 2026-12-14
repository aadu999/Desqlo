#!/bin/sh
# Everything, including consent, is inside a function so a truncated download cannot start installation.
set -eu
bootstrap() {
    if [ "$(id -u)" = 0 ]; then echo "Run without sudo as your desktop user." >&2; return 2; fi
    case "$(uname -s)" in
        Darwin)
            if ! xcode-select -p >/dev/null 2>&1; then
                echo "Install Apple Command Line Tools with xcode-select --install, then rerun." >&2
                return 2
            fi ;;
        Linux)
            . /etc/os-release
            case "$ID" in
                ubuntu) minimum=22.04 ;;
                debian|raspbian) minimum=12 ;;
                *) echo "Use the manual install guide for this Linux distribution." >&2; return 2 ;;
            esac
            dpkg --compare-versions "$VERSION_ID" ge "$minimum" || { echo "Requires $ID $minimum or newer."; return 2; } ;;
        *) echo "Install on a Mac or supported Linux PC. Other devices can use a browser."; return 2 ;;
    esac
    echo "Desqlo • Install from github.com/aadu999/Desqlo (main)"
    echo "Downloads and builds source as your user. Installs dependencies via APT or Homebrew as needed."
    echo "No public tunnel or automatic login service. A local pair starts view-only."
    printf 'Continue? [y/N] '
    read -r answer
    case "$answer" in y|Y|yes|YES) ;; *) return 0 ;; esac
    if ! command -v git >/dev/null; then
        sudo apt-get update
        sudo apt-get install -y --no-remove git ca-certificates
    fi
    umask 077
    base="$HOME/.local/share/desqlo"
    mkdir -p "$base"
    dir=$(mktemp -d "$base/source.XXXXXXXX")
    git clone --depth 1 --single-branch --branch main https://github.com/aadu999/Desqlo.git "$dir"
    cd "$dir"
    printf 'Source %s at ' "$dir"
    git rev-parse HEAD
    exec sh scripts/guided_install.sh
}
bootstrap </dev/tty
