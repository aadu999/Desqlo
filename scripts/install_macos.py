"""Build per-user Finder launchers from a Desqlo checkout or Mac release."""
import argparse
import os
from pathlib import Path
import plistlib
import shlex
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
MODULES = ("quickstart", "setup_ui", "setup_wizard", "freehand_task", "tool_setup")
ROLES = ("Server", "Agent", "Command Center")


def icon(directory, role="Agent"):
    name = {"Agent":"desqlo", "Server":"desqlo-server", "Command Center":"desqlo-console"}[role]
    icons = directory / "Desqlo.iconset"
    icons.mkdir(parents=True)
    source = ROOT / "packaging/linux/icons/hicolor"
    for size in (16, 32, 128, 256, 512):
        png = source / f"{size}x{size}/apps/{name}.png"
        shutil.copyfile(png, icons / f"icon_{size}x{size}.png")
        if size in (32, 256, 512):
            n = size // 2
            shutil.copyfile(png, icons / f"icon_{n}x{n}@2x.png")
    shutil.copyfile(source / f"1024x1024/apps/{name}.png", icons / "icon_512x512@2x.png")
    subprocess.run(["/usr/bin/iconutil", "-c", "icns", icons], check=True)
    return directory / "Desqlo.icns"


def build(app, role, binaries, image, agent_only=False):
    contents = app / "Contents"
    resources = contents / "Resources"
    launcher = contents / "MacOS/Desqlo"
    resources.mkdir(parents=True)
    launcher.parent.mkdir()
    shutil.copyfile(image, resources / image.name)
    info = dict(CFBundleName=app.stem, CFBundleDisplayName=app.stem,
                CFBundleIdentifier="one.desqlo." + role.replace(" ", ""),
                CFBundlePackageType="APPL", CFBundleExecutable=launcher.name,
                CFBundleIconFile=image.name, CFBundleVersion="1",
                NSHighResolutionCapable=True)
    (contents / "Info.plist").write_bytes(plistlib.dumps(info))
    script = "#!/bin/sh\nset -eu\numask 077\n"
    if role == "Command Center":
        script += "exec /usr/bin/open http://localhost:8090/\n"
    else:
        for name in MODULES:
            shutil.copyfile(ROOT / "scripts" / (name + ".py"), resources / (name + ".py"))
        (resources / "bin").mkdir()
        for package in (ROOT / "scripts").glob("qrcode*"):
            if package.is_dir() and (package.name == "qrcode" or package.name.endswith(".dist-info")):
                shutil.copytree(package, resources / package.name)
        for name in (("desqlo-agent",) if agent_only else ("desqlo-server", "desqlo-agent")):
            shutil.copy(binaries / name, resources / "bin" / name)

        script += 'export PATH="$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"\n'
        script += f'exec {shlex.quote(sys.executable)} -B -E -s setup_wizard.py --native-frame --page {role} --bin-dir "$PWD/bin"\n'
    if role != "Command Center":
        (resources / "start-wizard.sh").write_text(script)
        native = ROOT / "scripts/mac-launcher"
        if native.is_file():
            shutil.copyfile(native, launcher)
        else:
            # Source checkouts only. Release archives ship the native launcher.
            subprocess.run(["/usr/bin/clang", "-Os", ROOT / "scripts/mac_launcher.c",
                            "-o", launcher], check=True)
        launcher.chmod(0o755)
        subprocess.run(["/usr/bin/codesign", "--force", "--sign", "-", app], check=True)
        subprocess.run(["/usr/bin/codesign", "--verify", "--strict", app], check=True)
        return
    launcher.write_text(script)
    launcher.chmod(0o755)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=ROOT / ("bin" if (ROOT / "bin").is_dir() else "target/release"))
    parser.add_argument("--destination", type=Path, default=Path.home() / "Applications")
    parser.add_argument("--agent-only", action="store_true", help="install only the Agent app and binary")
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("Run on macOS.")
    try:
        import tkinter
        if tkinter.TkVersion < 8.6:
            parser.error("Use Python with Tk 8.6 or newer.")
    except ImportError:
        parser.error("Use Python with Tk installed.")
    for name in (("desqlo-agent",) if args.agent_only else ("desqlo-server", "desqlo-agent")):
        if not os.access(args.bin_dir / name, os.X_OK):
            parser.error(f"Missing {name}. Supply --bin-dir or build both binaries.")
    args.destination.mkdir(parents=True, exist_ok=True)
    apps = {role: args.destination / f"Desqlo {role}.app" for role in (("Agent",) if args.agent_only else ROLES)}
    for app in apps.values():
        if app.exists() or app.is_symlink():
            parser.error(f"Move the existing app before installing: {app}")
    with tempfile.TemporaryDirectory(dir=args.destination) as tmp:
        stage = Path(tmp)
        for role, app in apps.items():
            image = icon(stage / role, role)
            build(stage / app.name, role, args.bin_dir.resolve(), image, args.agent_only)
        for app in apps.values():
            (stage / app.name).rename(app)
            print(app)


if __name__ == "__main__":
    main()
