#!/usr/bin/env bash
# End-to-end test of the real stack: desqlo-server + headless desqlo-agent + Playwright (Chrome).
#
#   tests/e2e/run.sh                 # build, start stack on 127.0.0.1:8091, run the spec
#   tests/e2e/run.sh --repeat-each 3 # extra args are passed to `playwright test`
#
# Env: DESQLO_E2E_PORT (default 8091), DESQLO_E2E_CHANNEL (default "chrome"; set to "" to use the
# Playwright-bundled Chromium), DESQLO_E2E_KEEP=1 to keep the temp dir, DESQLO_E2E_SKIP_BUILD=1 to
# reuse the existing target/debug binaries.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
PORT="${DESQLO_E2E_PORT:-8091}"
PASSWORD="e2e-$(head -c 12 /dev/urandom | od -An -tx1 | tr -d ' \n')"
LABEL="e2e"

export PATH="$HOME/.local/bin:$PATH"

if [[ -f "$HOME/.local/share/desqlo-sysroot/env.sh" ]]; then
  # shellcheck disable=SC1091
  source "$HOME/.local/share/desqlo-sysroot/env.sh"
fi

if [[ "${DESQLO_E2E_SKIP_BUILD:-0}" == "1" ]]; then
  echo "==> DESQLO_E2E_SKIP_BUILD=1: using existing debug binaries"
else
  echo "==> building desqlo-server and desqlo-agent"
  (cd "$ROOT" && cargo build --locked -p desqlo-server -p desqlo-agent)
  cargo build --locked --manifest-path "$ROOT/native/server-panel/Cargo.toml"
fi
TARGET_DIR="$(cd "$ROOT" && cargo metadata --format-version 1 --no-deps | node -e 'let s="";process.stdin.on("data",d=>s+=d).on("end",()=>console.log(JSON.parse(s).target_directory))')"
PANEL_DIR="$(cargo metadata --manifest-path "$ROOT/native/server-panel/Cargo.toml" --format-version 1 --no-deps | node -e 'console.log(JSON.parse(require("fs").readFileSync(0)).target_directory)')"
export DESQLO_E2E_SETUP="$PANEL_DIR/debug/desqlo-desktop"
SERVER="$TARGET_DIR/debug/desqlo-server"
AGENT="$TARGET_DIR/debug/desqlo-agent"

if [[ ! -d "$HERE/node_modules/@playwright/test" ]]; then
  echo "==> installing Playwright (npm)"
  (cd "$HERE" && PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 npm install --no-audit --no-fund)
fi

if (exec 3<>"/dev/tcp/127.0.0.1/$PORT") 2>/dev/null; then
  echo "error: port $PORT is already in use; set DESQLO_E2E_PORT to a free port" >&2
  exit 1
fi

T="$(mktemp -d "${TMPDIR:-/tmp}/desqlo-e2e.XXXXXX")"
SERVER_PID=""
AGENT_PID=""
STATUS=1

cleanup() {
  # Only ever signal the processes this script started.
  for pid in "$AGENT_PID" "$SERVER_PID"; do
    if [[ -n "$pid" ]] && kill -0 "$pid" 2>/dev/null; then
      kill "$pid" 2>/dev/null || true
    fi
  done
  for pid in "$AGENT_PID" "$SERVER_PID"; do
    if [[ -n "$pid" ]]; then
      for _ in $(seq 50); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
      kill -9 "$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
    fi
  done
  if [[ "$STATUS" -ne 0 ]]; then
    echo "---- server log (tail) ----"; tail -n 40 "$T/server.log" 2>/dev/null || true
    echo "---- agent log (tail) ----"; tail -n 40 "$T/agent.log" 2>/dev/null || true
  fi
  if [[ "${DESQLO_E2E_KEEP:-0}" == "1" ]]; then
    echo "temp dir kept: $T"
  else
    rm -rf "$T"
  fi
}
trap cleanup EXIT
trap 'exit 130' INT TERM

mkdir -p "$T/home" "$T/files"
DB="$T/desqlo.db"

echo "==> initializing server database in $T"
"$SERVER" --db "$DB" init-admin --username admin --password "$PASSWORD" >/dev/null
TOKEN="$("$SERVER" --db "$DB" add-device --pair "$LABEL" | tail -n 1 | tr -d '[:space:]')"
[[ "$TOKEN" == DESQLO_ENROLL_* ]] || { echo "error: unexpected enrollment token format" >&2; exit 1; }

echo "==> starting desqlo-server on 127.0.0.1:$PORT"
DESQLO_FLEET_EVENTS=1 DESQLO_RP_ID=localhost DESQLO_RP_ORIGIN="http://localhost:$PORT" \
  "$SERVER" --db "$DB" serve --listen "127.0.0.1:$PORT" >"$T/server.log" 2>&1 &
SERVER_PID=$!
for _ in $(seq 100); do
  if curl -fsS -o /dev/null "http://127.0.0.1:$PORT/"; then break; fi
  kill -0 "$SERVER_PID" 2>/dev/null || { echo "error: server exited" >&2; exit 1; }
  sleep 0.1
done
curl -fsS -o /dev/null "http://127.0.0.1:$PORT/" || { echo "error: server did not come up" >&2; exit 1; }

echo "==> enrolling agent"
ENROLL_OUT="$(printf %s "$TOKEN" | HOME="$T/home" "$AGENT" --config "$T/agent.json" enroll --server "http://127.0.0.1:$PORT" --token-stdin --name e2e-host)"
if printf %s "$TOKEN" | HOME="$T/home" "$AGENT" --config "$T/replay.json" enroll --server "http://127.0.0.1:$PORT" --token-stdin 2>/dev/null; then
  echo "Pairing token reused" >&2
  exit 1
fi
unset TOKEN
echo "$ENROLL_OUT"
FINGERPRINT="$(printf '%s\n' "$ENROLL_OUT" | grep -Eo '([0-9a-f]{2}:){31}[0-9a-f]{2}' | head -n 1)"
[[ -n "$FINGERPRINT" ]] || { echo "error: no fingerprint in enroll output" >&2; exit 1; }

echo "==> starting desqlo-agent (headless)"
export DESQLO_TEST_REPORT="$T/reports.json"
printf '%s' '<testsuite><testcase/><testcase><failure>private-marker</failure></testcase><testcase><skipped/></testcase></testsuite>' >"$T/junit.xml"
python3 "$ROOT/scripts/report_tests.py" smoke "$T/junit.xml"
# Hermetic shell: clean HOME (no user rc files) and a known shell.
mkdir -p "$T/launchers"
printf '#!/bin/sh\nexit 1\n' >"$T/launchers/freehand"
chmod 700 "$T/launchers/freehand"
DESQLO_DISCOVER_AGENTS=1 PATH="$T/launchers:$PATH" DESQLO_HOST_PROFILE=trusted-operator HOME="$T/home" SHELL=/bin/bash RUST_LOG="${RUST_LOG:-info}" \
  "$AGENT" --config "$T/agent.json" run --headless >"$T/agent.log" 2>&1 &
AGENT_PID=$!

echo "==> running Playwright"
set +e
(
  cd "$HERE" && \
  DESQLO_E2E_SERVER="$SERVER" \
  DESQLO_E2E_URL="http://localhost:$PORT" \
  DESQLO_E2E_PASSWORD="$PASSWORD" \
  DESQLO_E2E_FINGERPRINT="$FINGERPRINT" \
  DESQLO_E2E_DEVICE_LABEL="$LABEL" \
  DESQLO_E2E_FILES_DIR="$T/files" \
  npx playwright test "$@"
)
STATUS=$?
set -e
kill -0 "$AGENT_PID" 2>/dev/null || { echo "error: agent exited during the run" >&2; STATUS=1; }
kill -0 "$SERVER_PID" 2>/dev/null || { echo "error: server exited during the run" >&2; STATUS=1; }
if [[ "$STATUS" == 0 ]]; then
  echo "==> verifying unattended fleet alert and recovery"
  wait_event() {
    for _ in $(seq 35); do
      if grep -F '"failed":"smoke"' "$T/server.log" | grep -F "$1" >/dev/null; then return 0; fi
      sleep 1
    done
    echo "Missing fleet event $1" >&2
    return 1
  }
  wait_event fleet_opened
  printf '%s' '<testsuite><testcase/></testsuite>' >"$T/junit.xml"
  python3 "$ROOT/scripts/report_tests.py" smoke "$T/junit.xml"
  wait_event fleet_cleared
  python3 - "$DB" <<'CHECK'
import sqlite3
import sys
with sqlite3.connect(sys.argv[1]) as db:
    assert db.execute("SELECT expires_at-created_at,used_at IS NOT NULL FROM enroll_tokens").fetchall() == [(300,1)]
    episodes = db.execute("SELECT opened,cleared FROM fleet_incidents WHERE alert=?",
                          ('{"failed":"smoke"}',)).fetchall()
if len(episodes) != 1 or episodes[0][1] is None or episodes[0][1] < episodes[0][0]:
    raise SystemExit("Expected exactly one durable, cleared smoke failure")
CHECK
fi
exit "$STATUS"
