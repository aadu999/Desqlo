#!/bin/sh
# Install only program files. Never replace state, launch services or signal a running process.
set -eu
umask 077
[ "$(id -u)" != 0 ] || exit 1
cd "$(dirname "$0")"
apps=$HOME/Applications
bin=$HOME/.local/bin
share=$HOME/.local/share
menu=$share/applications
full=yes
desktop=yes
# integrated-host-v1
agent_ui=yes
case "$1" in
  1) ;; 2) full=no ;; 3) desktop=no ;; 4) full=no desktop=no ;;
  6) agent_ui=no ;;
  5) if [ ! -d "$apps/Desqlo Server.app" ] && [ ! -e "$bin/desqlo-server" ]; then
       full=no
       if [ ! -d "$apps/Desqlo Agent.app" ] && [ ! -e "$bin/desqlo-agent" ]; then echo "No desktop installation to upgrade."; exit 1; fi
     elif [ ! -d "$apps/Desqlo Agent.app" ] && [ ! -e "$bin/desqlo-agent-setup" ]; then
       agent_ui=no
     fi ;;
  *) exit 2 ;;
esac
mkdir -p "$share/desqlo/backups"
backup=$(mktemp -d "$share/desqlo/backups/update.XXXXXXXX")
count=0
rollback(){
  while [ "$count" -gt 0 ]; do
    IFS= read -r path < "$backup/$count.path"
    if [ -e "$path" ]; then mv "$path" "$backup/$count.failed"; fi
    if [ -e "$backup/$count.old" ]; then mv "$backup/$count.old" "$path"; fi
    count=$((count-1))
  done
}
trap rollback EXIT
trap 'exit 1' INT TERM HUP
put(){
  dest=$1
  [ ! -L "$dest" ] || { echo "Refusing to replace a symlink at $dest"; exit 1; }
  next=$((count+1))
  if [ "$#" = 2 ]; then cp -R "$2" "$backup/$next.new"; fi
  printf '%s\n' "$dest" >"$backup/$next.path"
  if [ -e "$dest" ]; then mv "$dest" "$backup/$next.old"; fi
  count=$next
  if [ "$#" = 2 ]; then mv "$backup/$count.new" "$dest"; fi
}
retire(){ if [ -e "$1" ]; then put "$1"; fi; }
mkdir -p "$bin"
if [ -d "Desqlo Agent.app" ]; then
  mkdir -p "$apps"
  for role in Agent Server; do
    if [ "$role" = Server ] && [ "$full" = no ]; then continue; fi
    if [ "$role" = Agent ] && [ "$agent_ui" = no ]; then continue; fi
    bundle="Desqlo $role.app"
    codesign --verify --deep --strict "$bundle"
    put "$apps/$bundle" "$bundle"
  done
  retire "$apps/Desqlo Command Center.app"
else
  if [ "$full" = yes ]; then
    put "$bin/desqlo-server" bin/desqlo-server
    if [ -f bin/desqlo-tailnet.sh ]; then put "$bin/desqlo-tailnet.sh" bin/desqlo-tailnet.sh; fi
  fi
  if [ "$desktop" = no ]; then
    put "$bin/desqlo-agent-headless" bin/desqlo-agent-headless
  else
    put "$bin/desqlo-agent" bin/desqlo-agent
    put "$bin/desqlo-virtual-desktop" bin/desqlo-virtual-desktop
    icons=$share/icons/hicolor/256x256/apps
    mkdir -p "$icons" "$menu"
    case "$HOME" in *[!a-zA-Z0-9_./\ -]*) echo "Unsupported desktop path."; exit 1;; esac
    for role in Agent Server; do
      if [ "$role" = Server ] && [ "$full" = no ]; then continue; fi
      if [ "$role" = Agent ] && [ "$agent_ui" = no ]; then continue; fi
      slug=$(printf %s "$role" | tr A-Z a-z)
      icon=desqlo
      [ "$role" = Agent ] || icon=desqlo-server
      setup=$bin/desqlo-$slug-setup
      put "$setup" bin/desqlo-desktop
      put "$icons/$icon.png" "$icon.png"
      cat >"$backup/entry" <<MENU
[Desktop Entry]
Type=Application
Name=Desqlo $role
Exec="$setup"
Icon=$icon
Terminal=false
Categories=Network;RemoteAccess;
MENU
      put "$menu/one.desqlo.$role.desktop" "$backup/entry"
      retire "$HOME/.local/lib/desqlo-$slug-ui"
    done
    retire "$menu/one.desqlo.Console.desktop"
    for name in desqlo-tools desqlo-freehand desqlo-agent-launcher; do retire "$bin/$name"; done
  fi
fi
if [ "$full" = yes ] && [ -f bin/aether-mcp ]; then put "$bin/aether-mcp" bin/aether-mcp; fi
trap - EXIT INT TERM HUP
echo "Installed. Previous program files are in $backup"
