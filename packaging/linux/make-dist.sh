#!/bin/sh
# Builds the Linux release artifacts. Used by .github/workflows/release.yml and locally.
#
#   packaging/linux/make-dist.sh [--build] [--deb] [--headless-only] [--target TRIPLE] [--out DIR] [--label NAME]
#
#   --build   cargo build --release --locked: headless agent (--no-default-features, saved
#             as desqlo-agent-headless), then desqlo-server + aether-mcp (+ desktop desqlo-agent)
#   --deb     also build .debs with cargo-deb (desqlo-agent, desqlo-agent-headless,
#             desqlo-server, aether-mcp); needs `cargo install cargo-deb`
#   --x11-only     Native Xorg desktop and headless builds (Ubuntu 22.04).
#   --headless-only
#             skip the desktop agent (for distros whose PipeWire is too old for the
#             `pipewire` crate, e.g. Ubuntu 22.04, or cross-compiled RPi builds)
#   --target  cross-compilation Rust target triple (e.g. aarch64-unknown-linux-gnu,
#             armv7-unknown-linux-gnueabihf); implies cross-packaging deb variants
#   --out     output directory (default: target/dist)
#   --label   distro label used in file names (default: <ID>-<VERSION_ID> from os-release)
#
# Env: VERSION (default: workspace version from Cargo.toml), CARGO_TARGET_DIR,
# SOURCE_DATE_EPOCH (default: last commit time; used for reproducible tarball mtimes).
#
# Output: desqlo-<version>-linux-<arch>-<label>.tar.gz, *.deb, SHA256SUMS.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
cd "$repo"

build=0
deb=0
x11_only=0
headless_only=0
target=""
out=$repo/target/dist
label=""
while [ $# -gt 0 ]; do
    case $1 in
        --build) build=1 ;;
        --deb) deb=1 ;;
        --headless-only) headless_only=1 ;;
        --x11-only) x11_only=1 ;;
        --target) target=${2:?}; shift ;;
        --out) out=${2:?}; shift ;;
        --label) label=${2:?}; shift ;;
        -h | --help) sed -n '2,23p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
    shift
done

if [ "$x11_only" = 1 ] && { [ -n "$target" ] || [ "$headless_only" = 1 ]; }; then
    echo "--x11-only requires a native desktop build" >&2; exit 2
fi
if [ -z "$label" ]; then
    # shellcheck source=/dev/null
    label=$(. /etc/os-release && echo "${ID}-${VERSION_ID}")
fi
if [ -z "${VERSION:-}" ]; then
    VERSION=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p' Cargo.toml)
fi
if [ -n "$target" ]; then
    case $target in
        x86_64-*) arch=x86_64; strip_bin=strip ;;
        aarch64-*) arch=aarch64; strip_bin=aarch64-linux-gnu-strip ;;
        armv7-*) arch=armv7; strip_bin=arm-linux-gnueabihf-strip ;;
        *) arch=${target%%-*}; strip_bin=strip ;;
    esac
    target_flag="--target $target"
    target_dir=${CARGO_TARGET_DIR:-$repo/target}
    rel=$target_dir/$target/release
else
    case $(uname -m) in
        x86_64) arch=x86_64 ;;
        aarch64) arch=aarch64 ;;
        *) arch=$(uname -m) ;;
    esac
    strip_bin=strip
    target_flag=""
    target_dir=${CARGO_TARGET_DIR:-$repo/target}
    rel=$target_dir/release
fi
: "${SOURCE_DATE_EPOCH:=$(git log -1 --format=%ct 2>/dev/null || date +%s)}"
export SOURCE_DATE_EPOCH

if [ "$build" = 1 ]; then
    # shellcheck disable=SC2086
    cargo build --release --locked $target_flag -p desqlo-agent --no-default-features
    cp -f "$rel/desqlo-agent" "$rel/desqlo-agent-headless"
    if [ "$headless_only" = 1 ]; then
        # shellcheck disable=SC2086
        cargo build --release --locked $target_flag -p desqlo-server -p aether-mcp
    elif [ "$x11_only" = 1 ]; then
        cargo build --release --locked --no-default-features --features desktop -p desqlo-agent
        cargo build --release --locked -p desqlo-server -p aether-mcp
    else
        # shellcheck disable=SC2086
        cargo build --release --locked $target_flag -p desqlo-server -p desqlo-agent -p aether-mcp
    fi
fi
bins="desqlo-server desqlo-agent desqlo-agent-headless aether-mcp"
[ "$headless_only" = 1 ] && bins="desqlo-server desqlo-agent-headless aether-mcp"
for b in $bins; do
    if [ ! -x "$rel/$b" ]; then
        echo "error: $rel/$b missing (run with --build)" >&2
        exit 1
    fi
done

name=desqlo-$VERSION-linux-$arch-$label
stage=$out/$name
rm -rf "$stage"
mkdir -p "$stage/bin" "$stage/share/applications" "$stage/share/metainfo" \
    "$stage/share/icons" "$stage/share/desqlo/systemd"

for b in $bins; do
    install -m 0755 "$rel/$b" "$stage/bin/$b"
    if command -v "$strip_bin" >/dev/null 2>&1; then
        "$strip_bin" --strip-unneeded "$stage/bin/$b" 2>/dev/null || true
    fi
done
install -m 0755 "$here/desqlo-agent-launcher" "$here/desqlo-setup" "$stage/bin/"
install -m 0644 "$here/one.desqlo.Agent.desktop" "$here/one.desqlo.Console.desktop" "$here/one.desqlo.Server.desktop" \
    "$stage/share/applications/"
install -m 0644 "$here/one.desqlo.Agent.metainfo.xml" "$stage/share/metainfo/"
cp -R "$here/icons/hicolor" "$stage/share/icons/"
install -m 0644 "$here/desqlo-server.service" "$stage/share/desqlo/systemd/"
install -m 0644 "$here/deb/server/sysusers.conf" "$stage/share/desqlo/systemd/desqlo-server.sysusers.conf"
install -m 0644 "$here/deb/server/tmpfiles.conf" "$stage/share/desqlo/systemd/desqlo-server.tmpfiles.conf"
install -m 0755 "$here/install-desktop.sh" "$stage/"
install -m 0644 README.md "$stage/"
mkdir -p "$stage/scripts"
install -m 0644 scripts/ubuntu_setup.py scripts/tool_setup.py scripts/freehand_task.py scripts/quickstart.py scripts/setup_wizard.py scripts/workspaces.py scripts/setup_ui.py "$stage/scripts/"
if [ "$headless_only" != 1 ]; then
    install -m 0755 scripts/virtual-desktop.sh "$stage/scripts/"
fi
for f in LICENSE*; do [ -f "$f" ] && install -m 0644 "$f" "$stage/"; done
find "$stage" -type d -exec chmod 0755 {} +
find "$stage/share" -type f -exec chmod 0644 {} +

tarball=$out/$name.tar.gz
tar -C "$out" --sort=name --owner=0 --group=0 --numeric-owner \
    --mtime="@$SOURCE_DATE_EPOCH" -cf - "$name" | gzip -9n >"$tarball"
rm -rf "$stage"
echo "Created $tarball"

if [ "$deb" = 1 ]; then
    # 0.2.0-rc1 -> 0.2.0~rc1 so pre-releases sort before the final release.
    deb_version=$(echo "$VERSION" | tr - '~')
    revision="1~$(echo "$label" | tr -d -)"
    deb_args="--no-build $target_flag --deb-version $deb_version-$revision"
    # shellcheck disable=SC2086
    {
        [ "$headless_only" = 1 ] || cargo deb $deb_args -p desqlo-agent --output "$out"
        if [ -n "$target" ]; then
            cargo deb $deb_args -p desqlo-agent --variant headless-cross --output "$out"
            cargo deb $deb_args -p desqlo-server --variant cross --output "$out"
            cargo deb $deb_args -p aether-mcp --variant cross --output "$out"
        else
            cargo deb $deb_args -p desqlo-agent --variant headless --output "$out"
            cargo deb $deb_args -p desqlo-server --output "$out"
            cargo deb $deb_args -p aether-mcp --output "$out"
        fi
    }
    # GitHub replaces tildes in asset names. Match those names before hashing
    # and attesting the packages, preserving the Debian version inside.
    for package in "$out"/*_"$deb_version-$revision"_*.deb; do
        [ -f "$package" ] || continue
        filename=$(printf '%s' "${package##*/}" | tr '~' '.')
        mv -f "$package" "$out/$filename"
    done
fi

(
    cd "$out"
    rm -f SHA256SUMS
    set -- ./*.tar.gz
    for f in ./*.deb; do [ -e "$f" ] && set -- "$@" "$f"; done
    sha256sum -- "$@" | sed 's| \./| |' >SHA256SUMS
)
echo "Artifacts in $out:"
ls -l "$out"
