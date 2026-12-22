#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -n ${DESQLO_TEST_BIN_DIR:-} ]]; then
  bin="$DESQLO_TEST_BIN_DIR"
else
  cargo build --locked --no-default-features -p desqlo-server -p desqlo-agent
  bin="$(cargo metadata --no-deps --format-version 1 | python3 -c 'import sys,json; print(json.load(sys.stdin)["target_directory"])')/debug"
fi
# The fixture and test client communicate only over direct loopback.
unset http_proxy https_proxy all_proxy HTTP_PROXY HTTPS_PROXY ALL_PROXY
export NO_PROXY=127.0.0.1,localhost no_proxy=127.0.0.1,localhost
tmp=$(mktemp -d)
cleanup() {
  if [[ -n ${pid:-} ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" || true; fi
  rm -rf -- "$tmp"
}
trap cleanup EXIT
port="$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')"
base="http://127.0.0.1:$port"
password="$(python3 -c 'import secrets; print(secrets.token_hex(24))')"
server=("$bin/desqlo-server" --db "$tmp/fixture.db")
printf '%s\n' "$password" | "${server[@]}" init-admin >/dev/null
token=$("${server[@]}" add-device --pair mobile-fixture | tail -1 | tr -d '[:space:]')
"${server[@]}" serve --listen "127.0.0.1:$port" >"$tmp/server.log" 2>&1 &
pid=$!
for i in {1..80}; do
  kill -0 "$pid"
  if curl -q --noproxy '*' -fsS "$base/" >/dev/null 2>&1; then break; fi
  sleep 0.1
done
kill -0 "$pid"
printf '%s' "$token" | HOME="$tmp" "$bin/desqlo-agent" --config "$tmp/agent.json" enroll --server "$base" --token-stdin --name fixture >/dev/null
TEST_PORT="$port" TEST_PASSWORD="$password" cargo test --offline --locked --manifest-path mobile/core/Cargo.toml gateway_roundtrip -- --ignored
