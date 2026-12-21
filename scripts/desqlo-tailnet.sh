#!/bin/sh
# Run as the owner of an existing gateway, with Tailscale already signed in.
set -eu
umask 077
fail(){ printf '%s\n' "$*" >&2; exit 1; }
case "${1:-}" in
    status|peers|probe|start) ;;
    *) fail "Usage: desqlo-tailnet.sh status | peers | probe peer.name.ts.net | start /absolute/gateway.db [port]" ;;
esac
command -v jq >/dev/null || fail "Install jq to read local Tailscale status."
command -v tailscale >/dev/null || fail "Install the Tailscale CLI first."
command -v timeout >/dev/null || fail "Install coreutils for bounded Tailscale checks."
status=$(timeout -k 1 5 tailscale status --json 2>/dev/null) || fail "Check the local Tailscale daemon."
dns='def dns: .DNSName | strings | ascii_downcase | rtrimstr(".") | select(length <= 253 and test("^([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\\.){2,}ts\\.net\\z"));'
host=$(printf '%s' "$status" | jq -er "$dns"'select(.BackendState=="Running" and .Self.Online!=false) | .Self | dns') || fail "Sign in to Tailscale and enable MagicDNS."
if [ "$1" = peers ]; then
    echo "Online peers. Verify the address with your gateway owner before pairing."
    printf '%s' "$status" | jq -r "$dns"'.Peer[]? | select(.Online==true) | dns | "https://"+.' | sort -u
    exit 0
fi
if [ "$1" = probe ]; then
    [ "$#" = 2 ] || fail "Specify one online peer from peers."
    name=${2#https://}
    [ "$name" != "$host" ] || fail "Select a different computer."
    # Only use a literal overlay address from this peer's local status record.
    address=$(printf '%s' "$status" | jq -er --arg name "$name" "$dns"'
        [.Peer[]? | select(.Online==true and (dns==$name))]
        | select(length==1)
        | first(.[0].TailscaleIPs[]? | strings | select(
            (test("^100[.](6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])([.](0|[1-9][0-9]?|1[0-9]{2}|2[0-4][0-9]|25[0-5])){2}\\z"))
            or test("^fd7a:115c:a1e0:[0-9a-f:]+\\z")
        ))') || fail "Choose a unique online peer from peers."
    result=$(timeout -k 1 5 tailscale ping --until-direct=false --timeout=1s -c 2 "$address" 2>/dev/null) ||
        fail "Unknown path. Check that the peer is online and retry."
    # Do not echo raw ping output, which includes public IPs and port numbers.
    printf '%s\n' "$result" | awk '
        /^pong from / {
            label="Unknown path"
            if (sub(/^.*\) via /,"") && sub(/ in .+$/,"")) {
                if (/^DERP\([^)]*\)$/) label="DERP relay"
                else if (/^peer-relay\([^)]*\)$/) label="Peer relay"
                else if (/^([0-9]+\.[0-9]+\.[0-9]+\.[0-9]+|\[[0-9a-fA-F:]+\]):[0-9]+$/) label="Direct peer-to-peer"
            }
        }
        END {print (label ? label : "Unknown path") " (Tailscale path only)"; if (!label || label=="Unknown path") exit 1}'
    exit 0
fi
echo "Private address https://$host"
config=$(timeout -k 1 5 tailscale serve status --json 2>/dev/null) || fail "Check Serve permissions."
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
