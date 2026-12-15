#!/bin/sh
# Keep all input on the terminal, even when the script arrives through curl.
set -eu
version=0.4.0
base=https://github.com/aadu999/Desqlo/releases/download/v$version
fail(){ echo "$*" >&2; exit 1; }
platform(){
    os=$(uname -s)
    cpu=$(uname -m)
    case "$os" in
      Darwin)
        if [ "$(/usr/sbin/sysctl -n hw.optional.arm64 2>/dev/null || :)" = 1 ]; then cpu=arm64; fi
        case "$cpu" in arm64|aarch64) target=macos-aarch64-apple-darwin;; x86_64) target=macos-x86_64-apple-darwin;; *) fail "Unsupported Mac."; esac ;;
      Linux)
        . /etc/os-release
        # Pi OS can run 32-bit user space on a 64-bit kernel.
        case "$ID" in
          debian|raspbian|ubuntu)
            case "$(dpkg --print-architecture 2>/dev/null || :)" in
              amd64) cpu=x86_64 ;; arm64) cpu=aarch64 ;; armhf) cpu=armv7l ;;
              '') ;;
              *) fail "Unsupported Linux user space." ;;
            esac ;;
        esac
        major=${VERSION_ID%%.*}
        target=
        case "$ID:$cpu" in
          ubuntu:x86_64)
            if [ "$major" -ge 24 ]; then target=linux-x86_64-ubuntu-24.04
            elif [ "$major" -ge 22 ]; then target=linux-x86_64-ubuntu-22.04; fi ;;
          ubuntu:aarch64) if [ "$major" -ge 24 ]; then target=linux-aarch64-ubuntu-24.04-arm; fi ;;
          debian:*|raspbian:*)
            if [ "$major" -ge 12 ]; then
              case "$cpu:$desktop" in
                x86_64:*) target=linux-x86_64-ubuntu-22.04 ;;
                armv7l:no) target=linux-armv7-rpi-armv7 ;;
                aarch64:no) target=linux-aarch64-rpi-arm64 ;;
              esac
            fi ;;
        esac
        [ -n "$target" ] || fail "No compatible release. Raspberry Pi requires headless mode."
        if [ "$desktop" = yes ]; then
          [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] || fail "Run from a desktop terminal or choose headless."
          if [ "$target" = linux-x86_64-ubuntu-22.04 ] && [ -n "${WAYLAND_DISPLAY:-}" ]; then fail "Choose Xorg at login for this release."; fi
        fi ;;
      *) fail "Unsupported operating system." ;;
    esac
}
fetch(){
    echo "Downloading $1"
    curl -q -fsSL --proto '=https' --proto-redir '=https' --retry 3 "$2/$1" -o "$tmp/$1"
    if [ "$os" = Darwin ]; then digest=$(shasum -a 256 "$tmp/$1"); else digest=$(sha256sum "$tmp/$1"); fi
    [ "${digest%% *}" = "$3" ] || fail "Checksum mismatch. Installation stopped."
}
connector(){
    dir=$HOME/.local/share/desqlo/connectors
    if [ -x "$dir/cloudflared" ] || command -v cloudflared >/dev/null; then return; fi
    case "$os:$cpu" in
      Darwin:x86_64) asset=cloudflared-darwin-amd64.tgz; hash=09d1bf18ac1659e14d008e4111be2e312b0227173ace39f96219c8e1fa3bf5a7;;
      Darwin:*) asset=cloudflared-darwin-arm64.tgz; hash=898c3fbb9660b56c1badc03e9cb978e9c503c206dc9ce611126da681de726d60;;
      Linux:x86_64) asset=cloudflared-linux-amd64; hash=55a73f40dfac9bee4a3bde83d8e8ff9364ba35816c4921adca949dc4fb9ba3ef;;
      Linux:aarch64) asset=cloudflared-linux-arm64; hash=113022beb797eb4bb1fa4a32f451aac7ea013dbfad1a55ee22b59c424bf2d373;;
    esac
    fetch "$asset" https://github.com/cloudflare/cloudflared/releases/download/2026.12.0 "$hash"
    file=$tmp/$asset
    if [ "$os" = Darwin ]; then
      mkdir "$tmp/cf"
      tar -xzf "$file" -C "$tmp/cf"
      file=$(find "$tmp/cf" -type f -name cloudflared)
    fi
    mkdir -p "$dir"
    chmod 700 "$file"
    mv "$file" "$dir/cloudflared"
}
secret(){
    printf '%s' "$1"
    tty_state=$(stty -g)
    stty -echo
    IFS= read -r value
    stty "$tty_state"
    tty_state=
    echo
}
cleanup(){
    if [ -n "${tty_state:-}" ]; then stty "$tty_state"; fi
    if [ -n "${child:-}" ]; then kill "$child" 2>/dev/null || :; wait "$child" || :; fi
    rm -rf "$tmp"
}
password(){
    first= second=
    if [ -e "$state/gateway.db" ] || [ -e "$state/gateway-location" ]; then return; fi
    while :; do
        secret 'New admin password (12+ characters): '
        first=$value
        if [ "${#first}" -lt 12 ]; then echo "Too short. Try again."; continue; fi
        secret 'Confirm password: '
        second=$value
        [ "$first" = "$second" ] && break
        echo "Passwords differ. Try again."
    done
    unset value
}
headless(){
    if [ "$mode" = 3 ]; then
      mkdir -p "$state"
      db=$state/gateway.db
      [ ! -f "$state/gateway-location" ] || fail "Use the configured desktop gateway."
      if [ ! -e "$db" ]; then printf '%s\n' "$first" | "$server" --db "$db" init-admin; fi
      unset first second
      DESQLO_REQUIRE_STEPUP=true "$server" --db "$db" serve --listen 127.0.0.1:8090 --rp-id localhost --rp-origin http://localhost:8090 >"$tmp/server.log" &
      child=$!
      i=0
      until grep -q '^desqlo-server listening on ' "$tmp/server.log"; do
        kill -0 "$child" && [ "$i" -lt 15 ] || fail "Gateway unavailable. Check port 8090."
        sleep 1
        i=$((i+1))
      done
      if ! "$agent" fingerprint >/dev/null 2>&1; then
        "$server" --db "$db" add-device --pair -- "$name" | "$agent" enroll --server http://127.0.0.1:8090 --token-stdin
      fi
      echo "Open http://localhost:8090 and keep this terminal open. Ctrl+C stops both."
    else
      printf 'Trusted HTTPS gateway origin: '; IFS= read -r gateway
      printf '%s\n' "$gateway" | grep -Eq '^https://[A-Za-z0-9.-]+(:[0-9]+)?/?$' || fail "Expected an HTTPS hostname."
      secret 'One-time code: '
      printf '%s\n' "$value" | "$agent" enroll --server "$gateway" --token-stdin
      unset value
    fi
    env -i HOME="$HOME" PATH="$PATH" DESQLO_HOST_PROFILE=observer "$agent" run --headless
}
bootstrap(){
    [ "$(id -u)" != 0 ] || fail "Run as your regular user, without sudo."
    umask 077
    echo "Desqlo $version · prebuilt"
    echo "1  Server and Agent on this desktop"
    echo "2  Agent only on this desktop"
    echo "3  Server and Agent, headless"
    echo "4  Agent only, headless"
    echo "5  Upgrade installed desktop apps, keep pairing and running sessions"
    printf 'Choose 1–5, or Enter to cancel: '
    read -r mode
    case "$mode" in 1|2|5) desktop=yes;; 3|4) desktop=no;; '') return;; *) fail "Invalid selection.";; esac
    platform
    tmp=$(mktemp -d)
    child= tty_state=
    trap cleanup EXIT
    trap 'exit 1' HUP INT TERM
    state=$HOME/.local/share/desqlo/quickstart
    case "$target" in
# BEGIN DIGESTS
      linux-aarch64-rpi-arm64) checksum=9db7886ad96aa1cd3af6d6f8b2b03596a124aa47057f342d59e244c80f808729 ;;
      linux-armv7-rpi-armv7) checksum=48d2db8f28912503f99c25dcb88fbae993aab9db50918b9c426e0fbf4eff24b7 ;;
      linux-x86_64-ubuntu-22.04) checksum=4ca1d5f5bb875d04001910743704254d7f15267742eae868544defa33fa43235 ;;
      linux-aarch64-ubuntu-24.04-arm) checksum=3c93c487bc4e325728074ada23ef139f281f3c2bafdb7084696d0d02f3140fb7 ;;
      linux-x86_64-ubuntu-24.04) checksum=7d537a88634d4d77dfc3fed7e995c14d41ff94099b188866f491de199045e791 ;;
      macos-aarch64-apple-darwin) checksum=d78f2df67df54d0d9fd7f48187fa584c6b073d97dce7d30c73bf651e91e8415f ;;
      macos-x86_64-apple-darwin) checksum=c0ffa221bc29846a4917d00c98040c0da8f9e851dc8f754309ba845955022db9 ;;
# END DIGESTS
      *) fail "Missing release digest." ;;
    esac
    archive=desqlo-$version-$target.tar.gz
    fetch "$archive" "$base" "$checksum"
    mkdir "$tmp/app"
    tar -xzf "$tmp/$archive" -C "$tmp/app"
    if [ "$os" = Linux ] && [ "$desktop" = yes ]; then
      case "$target" in
        *24.04*) set -- libgtk-3-0t64 libpipewire-0.3-0t64 wl-clipboard ;;
        *) if [ "$ID" = debian ] && [ "$major" -ge 13 ]; then
             set -- libgtk-3-0t64
           else
             set -- libgtk-3-0
           fi ;;
      esac
      sudo apt-get update
      sudo apt-get install --no-remove --no-install-recommends -y procps libxkbcommon0 libdbus-1-3 xclip rsync "$@"
    fi
    set -- --local
    if [ "$mode" = 1 ]; then
      printf 'Access [1 local, 2 Cloudflare Quick, 3 existing named tunnel]: '; read -r access
      case "$access" in
        1|'') ;;
        2) connector; set -- --quick ;;
        3) printf 'DNS hostname: '; read -r host; printf 'Tunnel UUID: '; read -r uuid
           printf '%s\n' "$uuid" | grep -Eq '^[a-fA-F0-9-]{36}$' && [ -f "$HOME/.cloudflared/$uuid.json" ] || fail "Local tunnel credentials missing."
           connector; set -- --named "$host" "$uuid" ;;
        *) fail "Invalid selection." ;;
      esac
    fi
    sh "$tmp/app/install.sh" "$mode"
    if [ "$mode" = 5 ]; then echo "Open the updated apps at the next launch. Running sessions were left in place."; return; fi
    bin=$HOME/.local/bin
    if [ "$os" = Darwin ]; then
      s="$HOME/Applications/Desqlo Server.app/Contents"
      a="$HOME/Applications/Desqlo Agent.app/Contents"
      server=$s/Resources/bin/desqlo-server
      agent=$a/Resources/bin/desqlo-agent
      ui=$s/MacOS/Desqlo
      agent_ui=$a/MacOS/Desqlo
    else
      server=$bin/desqlo-server
      agent=$bin/desqlo-agent-headless
      ui=$bin/desqlo-server-setup
      agent_ui=$bin/desqlo-agent-setup
    fi
    case "$mode" in 1|3)
      printf 'Computer name [hostname]: '; IFS= read -r name
      name=${name:-$(hostname -s)}
      password ;;
    esac
    if [ "$desktop" = no ]; then headless; return; fi
    if [ "$mode" = 1 ]; then
      printf '%s\n%s\n' "$first" "$second" | "$ui" --bootstrap "$name"
      unset first second
      echo "For Cloudflare, open Cloudflare and confirm Start tunnel. In Agent, choose View only or pair a browser."
      nohup "$ui" "$@" </dev/null >/dev/null 2>&1 &
    else
      echo "Enter the trusted gateway and one-time code under Enroll."
    fi
    nohup "$agent_ui" </dev/null >/dev/null 2>&1 &
}
bootstrap </dev/tty
