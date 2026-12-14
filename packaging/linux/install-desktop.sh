#!/bin/sh
# Installs Desqlo binaries plus desktop integration (launcher, icons, .desktop entries,
# AppStream metainfo). Works from a release tarball or from packaging/linux in the repo.
#
#   ./install-desktop.sh                       per-user: ~/.local/bin + ~/.local/share
#   sudo ./install-desktop.sh --system         system-wide: /usr/local
#   ./install-desktop.sh --bin-dir target/release
#   ./install-desktop.sh --headless            install desqlo-agent-headless as desqlo-agent
#   ./install-desktop.sh --uninstall [--system]
#
# Options: --prefix DIR (bin -> DIR/bin, data -> DIR/share), --no-binaries.
# Re-running is safe; files are replaced in place. Agent config and services are left alone.
set -eu

here=$(cd "$(dirname "$0")" && pwd)

usage() { sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'; }

agent_only=0
mode=install
system=0
prefix=""
bin_src=""
headless=0
binaries=1
while [ $# -gt 0 ]; do
    case $1 in
        --system) system=1 ;;
        --prefix) prefix=${2:?--prefix needs a directory}; shift ;;
        --prefix=*) prefix=${1#*=} ;;
        --bin-dir) bin_src=${2:?--bin-dir needs a directory}; shift ;;
        --bin-dir=*) bin_src=${1#*=} ;;
        --headless) headless=1 ;;
        --agent-only) agent_only=1 ;;
        --no-binaries) binaries=0 ;;
        --uninstall) mode=uninstall ;;
        -h | --help) usage; exit 0 ;;
        *) echo "unknown option: $1" >&2; usage >&2; exit 2 ;;
    esac
    shift
done

if [ -n "$prefix" ]; then
    bindir=$prefix/bin
    datadir=$prefix/share
elif [ "$system" = 1 ]; then
    bindir=/usr/local/bin
    datadir=/usr/local/share
else
    bindir=$HOME/.local/bin
    datadir=${XDG_DATA_HOME:-$HOME/.local/share}
fi

# Source layout: release tarball (bin/ + share/) or the repo's packaging/linux directory.
if [ -d "$here/share/applications" ]; then
    src_apps=$here/share/applications
    src_icons=$here/share/icons/hicolor
    src_meta=$here/share/metainfo
    scripts=$here/scripts
    setup=$here/bin/desqlo-setup
    src_launcher=$here/bin/desqlo-agent-launcher
    [ -z "$bin_src" ] && bin_src=$here/bin
else
    src_apps=$here
    src_icons=$here/icons/hicolor
    src_meta=$here
    scripts=$here/../../scripts
    setup=$here/desqlo-setup
    src_launcher=$here/desqlo-agent-launcher
    [ -z "$bin_src" ] && bin_src=$(cd "$here/../.." && pwd)/target/release
fi

desktop_files="one.desqlo.Agent.desktop one.desqlo.Console.desktop one.desqlo.Server.desktop"
roles="agent server"
if [ "$agent_only" = 1 ]; then
    roles=agent
    desktop_files=one.desqlo.Agent.desktop
fi
metainfo=one.desqlo.Agent.metainfo.xml
icon_rel=$(cd "$src_icons" && find . -type f -name 'desqlo*.*' | sed 's|^\./||' | sort)

refresh_caches() {
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database -q "$datadir/applications" 2>/dev/null || true
    fi
    if [ -f "$datadir/icons/hicolor/index.theme" ] && command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -q -t -f "$datadir/icons/hicolor" 2>/dev/null || true
    fi
}

if [ "$mode" = uninstall ] && [ "$agent_only" = 1 ]; then
    echo "--agent-only is an install option" >&2
    exit 2
fi
if [ "$mode" = uninstall ]; then
    for f in desqlo-agent desqlo-server aether-mcp desqlo-agent-launcher desqlo-agent-setup desqlo-server-setup desqlo-freehand desqlo-tools; do
        rm -f "$bindir/$f"
    done
    for role in server agent; do
        ui="$bindir/../lib/desqlo-$role-ui"
        for module in quickstart setup_wizard setup_ui workspaces freehand_task tool_setup; do
            rm -f "$ui/$module.py"
        done
        rm -f "$ui/virtual-desktop.sh"
        rmdir "$ui" 2>/dev/null || true
    done
    for f in $desktop_files; do rm -f "$datadir/applications/$f"; done
    rm -f "$datadir/metainfo/$metainfo"
    for f in $icon_rel; do rm -f "$datadir/icons/hicolor/$f"; done
    refresh_caches
    echo "Removed Desqlo from $bindir and $datadir."
    echo "Agent config and the systemd --user service were kept. To remove the service:"
    echo "  systemctl --user disable --now desqlo-agent.service"
    echo "  rm ~/.config/systemd/user/desqlo-agent.service"
    exit 0
fi

mkdir -p "$bindir" "$datadir/applications" "$datadir/metainfo"

if [ "$binaries" = 1 ]; then
    agent=$bin_src/desqlo-agent
    # Headless-only tarballs ship just desqlo-agent-headless.
    if [ "$headless" = 1 ] || [ ! -f "$agent" ]; then agent=$bin_src/desqlo-agent-headless; fi
    installed=0
    if [ -f "$agent" ]; then
        install -m 0755 "$agent" "$bindir/desqlo-agent"
        installed=1
    fi
    if [ "$agent_only" = 0 ] && [ -f "$bin_src/desqlo-server" ]; then
        install -m 0755 "$bin_src/desqlo-server" "$bindir/desqlo-server"
        installed=1
    fi
    if [ "$agent_only" = 0 ] && [ -f "$bin_src/aether-mcp" ]; then
        install -m 0755 "$bin_src/aether-mcp" "$bindir/aether-mcp"
        installed=1
    fi
    if [ "$installed" = 0 ]; then
        echo "error: no desqlo binaries in $bin_src (use --bin-dir or --no-binaries)" >&2
        exit 1
    fi
fi
for role in $roles; do
    ui="$bindir/../lib/desqlo-$role-ui"
    mkdir -p "$ui"
    for module in quickstart setup_wizard setup_ui workspaces freehand_task tool_setup; do
        install -m 0644 "$scripts/$module.py" "$ui/"
    done
    if [ -f "$scripts/virtual-desktop.sh" ] && [ "$headless" = 0 ]; then
        install -m 0755 "$scripts/virtual-desktop.sh" "$ui/"
    fi
    install -m 0755 "$setup" "$bindir/desqlo-$role-setup"
done
install -m 0755 "$scripts/tool_setup.py" "$bindir/desqlo-tools"
install -m 0755 "$scripts/freehand_task.py" "$bindir/desqlo-freehand"
install -m 0755 "$src_launcher" "$bindir/desqlo-agent-launcher"

# Point the entries at the installed launcher so they work even if $bindir is not on PATH.
launcher=desqlo-
case $bindir in *[!A-Za-z0-9_./+-]*) ;; *) launcher=$bindir/desqlo- ;; esac
for f in $desktop_files; do
    sed -e "s|^Exec=desqlo-|Exec=$launcher|" \
        -e "s|^TryExec=desqlo-|TryExec=$launcher|" \
        "$src_apps/$f" >"$datadir/applications/$f.tmp"
    chmod 0644 "$datadir/applications/$f.tmp"
    mv -f "$datadir/applications/$f.tmp" "$datadir/applications/$f"
done
install -m 0644 "$src_meta/$metainfo" "$datadir/metainfo/$metainfo"
for f in $icon_rel; do
    mkdir -p "$(dirname "$datadir/icons/hicolor/$f")"
    install -m 0644 "$src_icons/$f" "$datadir/icons/hicolor/$f"
done
refresh_caches

echo "Installed Desqlo to $bindir and $datadir."
case ":$PATH:" in *":$bindir:"*) ;; *) echo "Note: $bindir is not on your PATH." ;; esac
if [ "$system" = 0 ] && [ -z "$prefix" ] && command -v systemctl >/dev/null 2>&1 &&
    systemctl --user is-active --quiet desqlo-agent.service 2>/dev/null; then
    echo "The agent service is running; restart it to use the new binary:"
    echo "  systemctl --user restart desqlo-agent.service"
fi
echo "Open Desqlo Agent, Desqlo Server or Desqlo Command Center from the app grid."
