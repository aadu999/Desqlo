#!/bin/sh
# Run under xvfb-run. The only browser action is captured by a local stub.
set -eu
repo=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export HOME="$tmp/home" XDG_DATA_HOME="$tmp/share" XDG_CONFIG_HOME="$tmp/config"
unset DESQLO_CONSOLE_URL DESQLO_AGENT_CONFIG
mkdir -p "$HOME" "$tmp/stubs"
printf '%s\n' '#!/bin/sh' 'printf "%s" "$1" > "$HOME/opened"' > "$tmp/stubs/xdg-open"
chmod +x "$tmp/stubs/xdg-open"
export PATH="$tmp/stubs:$PATH"
installer=${1:-$repo/packaging/linux/install-desktop.sh}
if [ "$#" -eq 0 ]; then "$installer" --no-binaries; else "$installer"; fi
for role in Agent Server Console; do
    entry=$XDG_DATA_HOME/applications/one.desqlo.$role.desktop
    desktop-file-validate "$entry"
    test -x "$(sed -n 's/^TryExec=//p' "$entry")"
    icon=$(sed -n 's/^Icon=//p' "$entry")
    test -s "$XDG_DATA_HOME/icons/hicolor/scalable/apps/$icon.svg"
    gio launch "$entry"
done
for n in $(seq 1 35); do
    if xwininfo -root -tree | grep -q 'Desqloagent' &&
       xwininfo -root -tree | grep -q 'Desqloserver' && test -f "$HOME/opened"; then
        break
    fi
    sleep .2
done
xwininfo -root -tree | grep '"Desqlo Agent".*Desqloagent'
xwininfo -root -tree | grep '"Desqlo Server".*Desqloserver'
test "$(cat "$HOME/opened")" = http://localhost:8090
"$installer" --uninstall
test ! -f "$HOME/.local/bin/desqlo-agent-setup"
test ! -f "$XDG_DATA_HOME/applications/one.desqlo.Server.desktop"
