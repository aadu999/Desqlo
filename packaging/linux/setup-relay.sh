#!/bin/sh
# Run from an extracted Linux archive on a dedicated, public Ubuntu machine.
# Only the explicitly requested system installation uses sudo.
set -eu
umask 077
if [ "$#" != 1 ] || [ "$(id -u)" -eq 0 ]; then
    echo "Run as your regular user on a public Ubuntu server: sh setup-relay.sh desk.example.org" >&2
    exit 1
fi
cd "$(dirname "$0")"
test -x ./bin/desqlo-server && test -f ./desqlo-relay.service || {
    echo "Run from the extracted Desqlo Linux archive." >&2
    exit 1
}
command -v systemctl >/dev/null
command -v sudo >/dev/null
if [ -e /etc/desqlo-relay ] || [ -e /usr/local/lib/desqlo-relay ] ||
   [ -e /etc/systemd/system/desqlo-relay.service ] || id desqlo-relay >/dev/null 2>&1; then
    echo "Existing relay or service account found. Preserve its keys and follow the upgrade guide." >&2
    exit 1
fi
echo "This installs and starts a public Desqlo relay on TCP 443 and 9443."
echo "The relay also tries to serve STUN on UDP 3478 for optional direct connections. No firewall or DNS changes."
printf 'Install on this public server? [y/N] '
read -r answer
case "$answer" in y|Y|yes) ;; *) exit 0 ;; esac
profile=$HOME/desqlo-relay
./bin/desqlo-server relay-init "$1" --dir "$profile"
sudo useradd --system --user-group --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin desqlo-relay
sudo install -d -m 0755 /usr/local/lib/desqlo-relay
sudo install -m 0755 ./bin/desqlo-server /usr/local/lib/desqlo-relay/desqlo-server
sudo install -d -m 0750 -g desqlo-relay /etc/desqlo-relay
sudo install -m 0600 -o desqlo-relay -g desqlo-relay "$profile/owner.json" /etc/desqlo-relay/owner.json
sudo install -m 0644 ./desqlo-relay.service /etc/systemd/system/desqlo-relay.service
sudo systemctl daemon-reload
sudo systemctl enable --now desqlo-relay.service
sleep 1
sudo systemctl is-active --quiet desqlo-relay.service || {
    echo "Check the relay service log and whether the ports are free. Keep your generated keys." >&2
    exit 1
}
rm "$profile/owner.json"
echo "Relay started. Privately transfer $profile/anywhere.json to your desktop and open Server → Anywhere."
