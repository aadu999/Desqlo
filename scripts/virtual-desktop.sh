#!/usr/bin/env bash
# Foreground Linux session, independent of the physical display.
set -euo pipefail
umask 077
agent=${DESQLO_AGENT_BIN:-desqlo-agent}
size=${1:-1600x900}
if [[ $# -gt 1 || ! $size =~ ^(1280x720|1600x900|1920x1080)$ ]]; then
  echo "Usage: virtual-desktop.sh [1280x720|1600x900|1920x1080]" >&2
  exit 2
fi
for tool in xvfb-run Xvfb xauth dbus-run-session xfce4-session python3 "$agent"; do
  command -v "$tool" >/dev/null || { echo "Missing dependency: $tool" >&2; exit 1; }
done
"$agent" inspect | python3 -c 'import json,sys
if not json.load(sys.stdin)["desktop"]: sys.exit("Use a desktop-enabled desqlo-agent")'
"$agent" fingerprint >/dev/null
unset WAYLAND_DISPLAY DISPLAY SESSION_MANAGER DBUS_SESSION_BUS_ADDRESS XAUTHORITY DESQLO_OPERATOR_UNTIL
export XDG_SESSION_TYPE=x11 DESQLO_HOST_PROFILE=observer
exec xvfb-run -a -s "-screen 0 ${size}x24 -nolisten tcp -noreset" dbus-run-session -- bash -c '
  set -eu
  xfce4-session &
  desktop=$!
  "$1" run &
  agent=$!
  cleanup() {
    kill "$agent" "$desktop" 2>/dev/null || true
    wait "$agent" "$desktop" 2>/dev/null || true
  }
  trap cleanup EXIT
  trap "exit 130" INT TERM HUP
  if [[ ${DESQLO_NAMED_WORKSPACE:-} == 1 ]]; then
    if [[ -n ${DESQLO_WORKSPACE_TOOL:-} ]]; then
      case "$DESQLO_WORKSPACE_TOOL" in
        codex|claude|copilot|opencode|freehand|antigravity|gemini) ;;
        *) exit 2 ;;
      esac
      xfce4-terminal --disable-server --working-directory="$HOME/Projects" --execute "$DESQLO_WORKSPACE_TOOL" &
    fi
    touch "$XDG_RUNTIME_DIR/ready"
  fi
  wait -n "$desktop" "$agent"
' desqlo-virtual "$agent"
