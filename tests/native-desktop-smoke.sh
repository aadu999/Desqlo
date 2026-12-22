#!/bin/sh
# Run on an isolated desktop or Xvfb with a release archive and loopback port 8090 available.
set -eu
archive=$1
export HOME=$(mktemp -d)
export XDG_CONFIG_HOME="$HOME/.config"
umask 077
tar -xzf "$archive" -C "$HOME"
cd "$HOME"
check_launcher(){
  entry="$HOME/.local/share/applications/one.desqlo.$1.desktop"
  png="$HOME/.local/share/icons/hicolor/256x256/apps/$2.png"
  grep -Fqx "StartupWMClass=one.desqlo.$1" "$entry"
  grep -Fqx "Icon=$png" "$entry"
  test -s "$png"
  cmp "$png" "$2.png"
}
# Verify one-launcher setup survives an upgrade and retains the host engine.
for mode in 6 5; do
  sh install.sh "$mode"
  if [ "$(uname)" = Darwin ]; then
    test -x "$HOME/Applications/Desqlo Server.app/Contents/Resources/bin/desqlo-agent"
    test ! -e "$HOME/Applications/Desqlo Agent.app"
  else
    check_launcher Server desqlo-server
    test -x "$HOME/.local/bin/desqlo-agent"
    test -x "$HOME/.local/bin/desqlo-server-setup"
    test ! -e "$HOME/.local/bin/desqlo-agent-setup"
    test ! -e "$HOME/.local/share/applications/one.desqlo.Agent.desktop"
  fi
done
sh install.sh 1
if [ "$(uname)" = Darwin ]; then
  s="$HOME/Applications/Desqlo Server.app/Contents/MacOS/Desqlo"
  a="$HOME/Applications/Desqlo Agent.app/Contents/MacOS/Desqlo"
  agent="$HOME/Applications/Desqlo Agent.app/Contents/Resources/bin/desqlo-agent"
else
  check_launcher Agent desqlo
  check_launcher Server desqlo-server
  b=$HOME/.local/bin
  test ! -e "$b/desqlo-tailnet.sh"
  test ! -e bin/desqlo-tailnet.sh
  s=$b/desqlo-server-setup
  a=$b/desqlo-agent-setup
  agent=$b/desqlo-agent
  test "$(find .local/share/applications -name 'one.desqlo.*.desktop' |wc -l)" -eq 2
fi
if printf 'short\nshort\n' | "$s" --bootstrap unit; then exit 12; fi
printf 'synthetic-local-secret\nsynthetic-local-secret\n' | "$s" --bootstrap unit
"$agent" fingerprint >fp
sh install.sh 5
if [ "$(uname)" != Darwin ]; then
  check_launcher Agent desqlo
  check_launcher Server desqlo-server
fi
"$s" --bootstrap unit </dev/null
"$agent" fingerprint |cmp - fp
mkdir -p .local/share/desqlo/operator
printf 'synthetic' >.local/share/desqlo/operator/browser.json
sh install.sh 5
test "$(cat .local/share/desqlo/operator/browser.json)" = synthetic
printf '%s\n' '{"op":"scan"}' '{"op":"plan","keys":["ruff"]}' '{"op":"apply","approval":"invalid"}' |
  DESQLO_TOOL_ALLOW= "$a" --web-session >catalog
grep -q '"tools":' catalog
test "$(grep -c '"error":' catalog)" = 2
echo "Native smoke checks passed in $HOME"
