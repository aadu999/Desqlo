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
    'status --json') echo '{"BackendState":"Running","Self":{"DNSName":"desk.lab.ts.net."},"Peer":{"a":{"Online":true,"DNSName":"peer.lab.ts.net."},"b":{"Online":true,"DNSName":"user@evil.lab.ts.net."}}}' ;;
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
touch busy
if ./desqlo-tailnet.sh start "$HOME/db"; then exit 1; fi
test ! -e shared
rm busy
if ./desqlo-tailnet.sh start "$HOME/db"; then exit 1; fi
test -f shared
echo 'Headless gateway check passed'
