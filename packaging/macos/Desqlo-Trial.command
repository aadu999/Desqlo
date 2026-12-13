#!/bin/bash
# A disposable, foreground observer session. No LaunchAgent or permanent enrollment.
set -euo pipefail
umask 077
fail() { echo "$*" >&2; exit 1; }
[[ $(uname -s) == Darwin ]] || fail "Run this on the Mac you want to view."
case $(uname -m) in
  arm64)
    cpu=aarch64; cf=arm64
    app_hash=85dacab3a7838d6390c665b3d6c886f19ebe291a76b6d354ad3fc06ed3d18ad0
    cf_hash=898c3fbb9660b56c1badc03e9cb978e9c503c206dc9ce611126da681de726d60 ;;
  x86_64)
    cpu=x86_64; cf=amd64
    app_hash=dfeee8226375c04dd1e03e77ad1639fa3ce2df615badeba6b1869015429d623f
    cf_hash=09d1bf18ac1659e14d008e4111be2e312b0227173ace39f96219c8e1fa3bf5a7 ;;
  *) fail "Unsupported Mac architecture." ;;
esac
echo "This opens a public Cloudflare URL for 30 minutes. Anyone with your trial login can view your screen."
echo "Close sensitive windows first. No remote input, shell or file access is enabled."
read -r -p "Type VIEW to start or press Return to cancel: " answer
[[ $answer == VIEW ]] || exit 0
trial=$(mktemp -d "${TMPDIR:-/tmp}/desqlo.XXXXXXXX")
tunnel= server= agent=
cleanup() {
  trap - EXIT HUP INT TERM
  for pid in "$tunnel" "$agent" "$server"; do
    if [[ -n $pid ]]; then kill "$pid" 2>/dev/null || true; fi
  done
  wait || true
  rm -rf -- "$trial"
}
trap cleanup EXIT
trap 'exit 130' HUP INT TERM
cd "$trial"
fetch() {
  curl --proto '=https' --proto-redir '=https' -fsSL --max-time 180 --retry 2 -o "$2" "$1"
  printf '%s  %s\n' "$3" "$2" | shasum -a 256 -c -
  tar -xzf "$2"
}
bundle=desqlo-0.3.0-macos-$cpu
fetch "https://github.com/aadu999/Desqlo/releases/download/v0.3.0/$bundle.tar.gz" app.tgz "$app_hash"
fetch "https://github.com/cloudflare/cloudflared/releases/download/2026.12.0/cloudflared-darwin-$cf.tgz" tunnel.tgz "$cf_hash"
bin="$trial/$bundle/bin"
for tool in desqlo-agent desqlo-server aether-mcp; do "$bin/$tool" --help >/dev/null; done
read -r -s -p 'New trial admin password (16+ characters, never reuse an existing password): ' pw
echo
[[ ${#pw} -ge 16 ]] || fail "Password too short."
printf '%s\n' "$pw" | "$bin/desqlo-server" --db trial.db init-admin
unset pw
port=$((49152 + RANDOM % 16384))
local_url="http://127.0.0.1:$port"
if lsof -nP -iTCP:"$port" -sTCP:LISTEN >/dev/null; then fail "Port busy. Retry."; fi
mkdir cf-home
HOME="$trial/cf-home" ./cloudflared tunnel --no-autoupdate --url "$local_url" >cf.log 2>&1 &
tunnel=$!
deadline=$(( $(date +%s) + 1800 ))
url=
for ((i=0; i<45; i++)); do
  kill -0 "$tunnel" 2>/dev/null || break
  url=$(grep -Eo 'https://[a-z0-9-]+\.trycloudflare\.com' cf.log | head -1 || true)
  [[ -z $url ]] || break
  sleep 1
done
[[ -n $url ]] || fail "Cloudflare could not create a Quick Tunnel."
"$bin/desqlo-server" --db trial.db serve --listen "127.0.0.1:$port" --rp-id "${url#https://}" --rp-origin "$url" >server.log 2>&1 &
server=$!
for ((i=0; i<20; i++)); do
  sleep 1
  kill -0 "$server" || fail "Gateway startup failed."
  curl -fs --max-time 2 "$local_url/" -o local.html && break
done
[[ -s local.html ]] || fail "Local gateway unavailable."
for ((i=0; i<12; i++)); do
  if curl -fs --max-time 5 "$url/" -o public.html && cmp -s local.html public.html; then break; fi
  sleep 2
done
(( i < 12 )) || fail "Public gateway check failed."
"$bin/desqlo-server" --db trial.db add-device --pair Mac | tail -1 |
  "$bin/desqlo-agent" --config "$trial/agent.json" enroll --server "$local_url" --token-stdin --name Mac
DESQLO_HOST_PROFILE=observer "$bin/desqlo-agent" --config "$trial/agent.json" run >agent.log 2>&1 &
agent=$!
echo "Sign in as admin at $url and compare the device fingerprint above."
echo "Allow Screen Recording for the terminal if prompted. Press Ctrl+C to end the trial."
while (( $(date +%s) < deadline )); do
  kill -0 "$server" "$agent" "$tunnel" 2>/dev/null || fail "A trial service stopped."
  sleep 2
done
