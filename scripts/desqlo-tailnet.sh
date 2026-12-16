#!/bin/sh
# Run as the owner of an existing gateway, with Tailscale already signed in.
set -eu
umask 077
fail(){ printf '%s\n' "$*" >&2; exit 1; }
case "${1:-}" in
    status|peers|start) ;;
    *) fail "Usage: desqlo-tailnet.sh status | peers | start /absolute/gateway.db [port]" ;;
esac
command -v jq >/dev/null || fail "Install jq to read local Tailscale status."
command -v tailscale >/dev/null || fail "Install the Tailscale CLI first."
status=$(tailscale status --json) || fail "Check the local Tailscale daemon."
dns='def dns: .DNSName | strings | ascii_downcase | rtrimstr(".") | select(length <= 253 and test("^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\\.){2,}ts\\.net\\z"));'
host=$(printf '%s' "$status" | jq -er "$dns"'select(.BackendState=="Running" and .Self.Online!=false) | .Self | dns') || fail "Sign in to Tailscale and enable MagicDNS."
if [ "$1" = peers ]; then
    echo "Online peers. Verify the address with your gateway owner before pairing."
    printf '%s' "$status" | jq -r "$dns"'.Peer[]? | select(.Online==true) | dns | "https://"+.' | sort -u
    exit 0
fi
echo "Private address https://$host"
config=$(tailscale serve status --json) || fail "Check Serve permissions."
printf '%s' "$config" | jq -e '. == null or . == {}' >/dev/null || fail "Existing Tailscale configuration. No changes made."
[ "$1" = start ] || exit 0
[ "$(id -u)" != 0 ] || fail "Run as the gateway owner without sudo."
db=${2:-}
case "$db" in /*) ;; *) fail "Specify an absolute path to an initialized gateway database.";; esac
[ -f "$db" ] && [ -s "$db" ] || fail "Gateway database missing."
port=${3:-8090}
case "$port" in 0*|*[!0-9]*) fail "Expected a loopback port.";; esac
[ "$port" -ge 1024 ] && [ "$port" -le 65535 ] || fail "Port must be 1024–65535."
bin=$(dirname "$0")/desqlo-server
[ -x "$bin" ] || bin=desqlo-server
tmp=$(mktemp -d)
server= connector=
cleanup(){
    for pid in "$connector" "$server"; do
        if [ -n "$pid" ]; then kill "$pid" 2>/dev/null || :; wait "$pid" 2>/dev/null || :; fi
    done
    rm -f "$tmp/ready"
    rmdir "$tmp"
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP
DESQLO_REQUIRE_STEPUP=true "$bin" --db "$db" serve --listen "127.0.0.1:$port" --rp-id "$host" --rp-origin "https://$host" >"$tmp/ready" &
server=$!
i=0
until grep -q '^desqlo-server listening on ' "$tmp/ready"; do
    kill -0 "$server" 2>/dev/null && [ "$i" -lt 15 ] || fail "Gateway unavailable. Check the database and port."
    i=$((i+1))
    sleep 1
done
tailscale serve --https=443 "http://127.0.0.1:$port" &
connector=$!
while kill -0 "$server" 2>/dev/null && kill -0 "$connector" 2>/dev/null; do sleep 1; done
fail "Server or Tailscale Serve exited. Stopping private sharing."
