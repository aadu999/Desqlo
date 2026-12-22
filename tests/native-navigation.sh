#!/bin/sh
# Use only inside a disposable Xvfb display. No enrollment, sharing or private files.
set -eu
export HOME=$(mktemp -d)
export XDG_CONFIG_HOME="$HOME/.config" XDG_DATA_HOME="$HOME/.local/share"
umask 077
tar -xzf "$1" -C "$HOME"
cd "$HOME"
sh install.sh 1
# Read the active rail fill (#103633) from the real GTK window. The release
# image already includes Xlib development files via libgtk-3-dev.
cc -x c -o rail-probe - -lX11 <<'C'
#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <stdio.h>
#include <stdlib.h>
int main(int argc, char **argv) {
    Display *d = XOpenDisplay(NULL);
    if (!d || argc != 2) return 1;
    Window w = strtoul(argv[1], NULL, 0);
    XWindowAttributes a;
    if (!XGetWindowAttributes(d, w, &a) || a.width < 180) return 1;
    XImage *img = XGetImage(d, w, 60, 0, 120, a.height, AllPlanes, ZPixmap);
    if (!img) return 1;
    int first = -1, last = -1, rows = 0;
    for (int y = 0; y < a.height; ++y) {
        int hits = 0;
        for (int x = 0; x < 120; ++x)
            if ((XGetPixel(img, x, y) & 0xffffff) == 0x103633) ++hits;
        if (hits < 60) continue;
        if (first < 0) first = y;
        last = y;
        ++rows;
    }
    XDestroyImage(img);
    XCloseDisplay(d);
    if (rows < 20 || last - first > 47) return 1;
    printf("%d\n", (first + last) / 2);
    return 0;
}
C
wait_selected(){
    # Wait for first paint or the end of a style transition. A miss or a
    # repeated click on the previous button must fail even if the app lives.
    actual=
    for attempt in $(seq 1 30); do
        if actual=$(./rail-probe "$window"); then
            if [ -z "${1:-}" ] || { [ "$actual" -ge "$(($1-5))" ] && [ "$actual" -le "$(($1+5))" ]; }; then
                echo "$actual"
                return 0
            fi
        fi
        sleep .1
    done
    echo "$role expected selected row at y=${1:-initial}, observed ${actual:-none}" >&2
    return 1
}
for role in server agent; do
    "$HOME/.local/bin/desqlo-$role-setup" >"$role.log" 2>&1 &
    pid=$!
    trap 'kill "$pid" 2>/dev/null || :' EXIT
    window=$(timeout 15 xdotool search --sync --all --onlyvisible --pid "$pid" --name '^Desqlo (Agent|Server)$' | head -1)
    test -n "$window"
    # Fresh installations start on Account (Server) or Enroll (Agent).
    # Calibrate against the rendered row so title bar and shadow offsets
    # are included. GTK rail rows are 45px + 2px border + 6px spacing.
    if [ "$role" = server ]; then count=9; initial=4; else count=6; initial=1; fi
    origin=$(wait_selected)
    first=$((origin - initial*53))
    for index in $(seq 0 $((count-1))); do
        y=$((first + 53*index))
        xdotool mousemove --window "$window" 80 "$y" click 1
        wait_selected "$y" >/dev/null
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
