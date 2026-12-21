#!/bin/sh
# Stub Tailscale and the gateway. Never use a live network or database.
set -eu
umask 077
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export HOME=$work PATH="$work:$PATH"
cp scripts/desqlo-tailnet.sh "$work/"
cd "$work"
echo fixture >db
cat >tailscale <<'STUB'
#!/bin/sh
case "$*" in
    'status --json') echo '{"BackendState":"Running","Self":{"DNSName":"desk.lab.ts.net."},"Peer":{"a":{"Online":true,"DNSName":"peer.lab.ts.net.","TailscaleIPs":["100.72.1.3"]},"c":{"Online":false,"DNSName":"away.lab.ts.net.","TailscaleIPs":["100.72.1.4"]},"b":{"Online":true,"DNSName":"user@evil.lab.ts.net."}}}' ;;
    'ping --until-direct=false --timeout=1s -c 2 100.72.1.3')
        echo "pong from peer (100.72.1.3) via DERP(lhr) in 12ms"
        echo "pong from peer (100.72.1.3) via ${VIA:-192.0.2.1:41641} in 4ms"
        ;;
    ping*) touch unexpected; exit 3 ;;
    'serve status --json') if [ -e busy ]; then echo '{"TCP":{"443":{}}}'; else echo '{}'; fi ;;
    'serve --https=443 http://127.0.0.1:8090') touch shared ;;
    *) exit 10 ;;
esac
STUB
cat >desqlo-server <<'STUB'
#!/bin/sh
test "$*" = "--db $HOME/db serve --listen 127.0.0.1:8090 --rp-id desk.lab.ts.net --rp-origin https://desk.lab.ts.net" || exit 1
echo "desqlo-server listening on 127.0.0.1:8090"
exec sleep 45
STUB
chmod +x tailscale desqlo-server
./desqlo-tailnet.sh status |grep -q 'https://desk.lab.ts.net'
test "$(./desqlo-tailnet.sh peers |tail -n +2)" = 'https://peer.lab.ts.net'
test "$(./desqlo-tailnet.sh probe https://peer.lab.ts.net)" = "Direct peer-to-peer (Tailscale path only)"
test "$(VIA='DERP(fra)' ./desqlo-tailnet.sh probe peer.lab.ts.net)" = "DERP relay (Tailscale path only)"
test "$(VIA='peer-relay(100.70.1.2)' ./desqlo-tailnet.sh probe peer.lab.ts.net)" = "Peer relay (Tailscale path only)"
if VIA=unexpected ./desqlo-tailnet.sh probe peer.lab.ts.net; then exit 1; fi
for invalid in away.lab.ts.net 100.72.1.3 --help missing.lab.ts.net; do
    if ./desqlo-tailnet.sh probe "$invalid"; then exit 1; fi
done
test ! -e unexpected
touch busy
if ./desqlo-tailnet.sh start "$HOME/db"; then exit 1; fi
test ! -e shared
rm busy
if ./desqlo-tailnet.sh start "$HOME/db"; then exit 1; fi
test -f shared
echo 'Headless gateway check passed'
