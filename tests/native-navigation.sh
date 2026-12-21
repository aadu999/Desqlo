#!/bin/sh
# Use only inside a disposable Xvfb display. No enrollment, sharing or private files.
set -eu
export HOME=$(mktemp -d)
export XDG_CONFIG_HOME="$HOME/.config" XDG_DATA_HOME="$HOME/.local/share"
umask 077
tar -xzf "$1" -C "$HOME"
cd "$HOME"
sh install.sh 1
for role in server agent; do
    "$HOME/.local/bin/desqlo-$role-setup" >"$role.log" 2>&1 &
    pid=$!
    trap 'kill "$pid" 2>/dev/null || :' EXIT
    window=$(timeout 15 xdotool search --sync --all --onlyvisible --pid "$pid" --name '^Desqlo (Agent|Server)$' | head -1)
    test -n "$window"
    if [ "$role" = server ]; then count=9; else count=6; fi
    for index in $(seq 0 $((count-1))); do
        xdotool mousemove --window "$window" 80 $((157+53*index)) click 1
        sleep .25
        kill -0 "$pid"
        if [ -n "${SCREENSHOTS:-}" ]; then
            import -window "$window" "$SCREENSHOTS/$role-$index.png"
        fi
    done
    kill "$pid"
    wait "$pid" || :
    trap - EXIT
    if grep -E 'Gtk-(CRITICAL|ERROR)|Theme parsing error' "$role.log"; then exit 1; fi
    echo "$role opened and navigated $count sections"
done
