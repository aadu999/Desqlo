#!/bin/sh
# Run from repo root with the matching engine directory, platform and release directory.
set -eu
src=$1 platform=$2 out=$3
mkdir -p "$out"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
root=$stage/root
mkdir -p "$root/bin"
sh packaging/native/stage-workers.sh "$root"
cp packaging/native/install.sh "$root/"
case "$platform" in
 macos-*)
   ui=target/native/${platform#macos-}
   for role in Server Agent; do
     name=desqlo
     [ "$role" = Agent ] || name=desqlo-server
     b="$root/Desqlo $role.app"
     c=$b/Contents
     r=$c/Resources
     mkdir -p "$c/MacOS" "$r/bin"
     cp "$ui" "$c/MacOS/Desqlo"
     cp "$src/desqlo-agent" "$r/bin/"
     if [ "$role" = Server ]; then cp "$src/desqlo-server" "$r/bin/"; fi
     icons="$stage/$role.iconset"
     mkdir "$icons"
     for n in 16 32 128 256 512; do
       for factor in 1 2; do
         size=$((n*factor))
         suffix=
         [ "$factor" = 1 ] || suffix=@2x
         cp "packaging/linux/icons/hicolor/${size}x$size/apps/$name.png" "$icons/icon_${n}x$n$suffix.png"
       done
     done
     iconutil -c icns "$icons" -o "$r/Desqlo.icns"
     cat >"$c/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>one.desqlo.$role</string>
<key>CFBundleName</key><string>Desqlo $role</string>
<key>CFBundleExecutable</key><string>Desqlo</string>
<key>CFBundleIconFile</key><string>Desqlo.icns</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.6.1</string>
<key>CFBundleVersion</key><string>601</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSScreenCaptureUsageDescription</key><string>Share the screen during an active Desqlo session.</string>
</dict></plist>
PLIST
     for f in "$r/bin/"* "$b"; do codesign --force --sign - "$f"; done
     codesign --verify --deep --strict "$b"
   done ;;
 linux-*)
   cp "$src/desqlo-server" "$src/desqlo-agent-headless" "$root/bin/"
   case "$platform" in
    *ubuntu*)
     arch=x86_64
     case "$platform" in *-arm) arch=aarch64;; esac
     cp "$src/desqlo-agent" "$root/bin/"
     cp "target/native/$arch-unknown-linux-gnu" "$root/bin/desqlo-desktop"
     cp scripts/virtual-desktop.sh "$root/bin/desqlo-virtual-desktop"
     cp packaging/linux/icons/hicolor/256x256/apps/desqlo.png packaging/linux/icons/hicolor/256x256/apps/desqlo-server.png "$root/" ;;
   esac ;;
 *) exit 2 ;;
esac
if [ -f "$src/aether-mcp" ]; then cp "$src/aether-mcp" "$root/bin/"; fi
COPYFILE_DISABLE=1 tar -czf "$out/desqlo-${VERSION:-0.6.1}-$platform.tar.gz" -C "$root" .
