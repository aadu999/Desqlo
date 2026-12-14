#!/bin/sh
# Read choices from the terminal, never the download pipe. No Git or Rust required.
set -eu
bootstrap() {
    if [ "$(id -u)" = 0 ]; then echo "Run as your regular user, without sudo." >&2; return 2; fi
    umask 077
    echo "Desqlo · prebuilt release candidate 0.4.0-rc.1"
    echo "1  New gateway and local agent (desktop)"
    echo "2  Agent only — join an existing gateway (desktop)"
    echo "3  New gateway and local agent (headless)"
    echo "4  Agent only — join an existing gateway (headless)"
    echo "5  Upgrade Server controls only · existing desktop installation"
    printf 'Choose 1–5, or Enter to cancel: '
    read -r mode
    case "$mode" in 1|2|3|4|5) ;; '') return 0 ;; *) echo "Invalid selection." >&2; return 2 ;; esac
    py=python3
    case "$(uname -s)" in
        Darwin)
            if [ "$mode" = 5 ] && "$py" -I -c 'import sys;sys.exit(sys.version_info < (3,10))' 2>/dev/null; then
                :
            elif ! "$py" -I -c 'import tkinter,sys;sys.exit(sys.version_info < (3,10) or tkinter.TkVersion < 8.6)' 2>/dev/null; then
                if ! command -v brew >/dev/null; then
                    echo "Install Python 3.10+ with Tk 8.6, then retry." >&2; return 2
                fi
                printf 'Install Python and Tk using Homebrew? [y/N] '
                read -r answer
                case "$answer" in y|Y) ;; *) return 0 ;; esac
                brew install python@3.13 python-tk@3.13
                py="$(brew --prefix python@3.13)/bin/python3.13"
            fi ;;
        Linux)
            if ! python3 -I -c 'import sys;sys.exit(sys.version_info < (3,10))' 2>/dev/null; then
                echo "Python 3.10+ is required. Install python3 with APT and retry." >&2; return 2
            fi ;;
        *) echo "This installer supports macOS and Linux. Use a browser on other devices." >&2; return 2 ;;
    esac
    "$py" -I - "$mode" 3</dev/tty <<'PYTHON'
import getpass
import hashlib
import os
from pathlib import Path, PurePosixPath
import platform
import re
import shutil
import subprocess as sp
import sys
import tarfile
import tempfile

VERSION = "0.4.0-rc.1"
REPO = "https://github.com/aadu999/Desqlo"
MANIFEST = "511407883cbe30bc7c099975bb2f7455ca409e7c277af4323f5e12a28cf17062"


def target(system, machine, distro, version, desktop, wayland):
    if system == "Darwin" and machine in ("x86_64", "arm64", "aarch64"):
        return "macos-" + ("x86_64" if machine == "x86_64" else "aarch64")
    if system != "Linux":
        raise ValueError("No matching release for this operating system or CPU.")
    if distro == "ubuntu" and version >= (22, 4):
        if machine == "x86_64":
            if version >= (24, 4):
                return "linux-x86_64-ubuntu-24.04"
            if desktop and wayland:
                raise ValueError("Select Ubuntu on Xorg at login or choose headless mode.")
            return "linux-x86_64-ubuntu-22.04"
        if machine == "aarch64" and version >= (24, 4):
            return "linux-aarch64-ubuntu-24.04-arm"
    if distro in ("debian", "raspbian") and version >= (12,):
        if machine == "x86_64":
            if desktop and wayland:
                raise ValueError("The Debian x86 build needs Xorg or headless mode.")
            return "linux-x86_64-ubuntu-22.04"
        if not desktop and machine in ("aarch64", "armv7l"):
            return "linux-aarch64-rpi-arm64" if machine == "aarch64" else "linux-armv7-rpi-armv7"
    raise ValueError("No compatible binary. Raspberry Pi OS requires headless mode. No source build attempted.")


def download(name, destination, expected, base=f"{REPO}/releases/download/v{VERSION}"):
    if not re.fullmatch("[0-9a-f]{64}", expected):
        raise ValueError("This candidate is awaiting release verification. Retry once published.")
    sp.run(["curl", "-q", "-fsSL", "--proto", "=https", "--proto-redir", "=https",
            "--retry", "3", "--connect-timeout", "15", "--max-time", "600", "-o", destination,
            f"{base}/{name}"], check=True)
    if checksum(destination) != expected:
        raise ValueError("Checksum mismatch for " + name)


def checksum(destination):
    with destination.open("rb") as stream:
        digest = hashlib.sha256()
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


# Remove this compatibility step when the pinned release includes prompt retries.
def update_prompt(path):
    if checksum(path) != "a3dd5fe2d4c3df6b54322b56e91484b7864eb33181091243c009655e11f75d45":
        raise ValueError("Unexpected RC1 setup helper.")
    source = path.read_text()
    replacement = r"""        message = "Password: "
        try:
            while True:
                password = prompt(message)
                if len(password) < 12 or any(c in password for c in "\r\n\0"):
                    message = "Use at least 12 characters on one line.\nPassword: "
                elif password != prompt("Confirm password: "):
                    message = "Passwords did not match. Try again.\nPassword: "
                else:
                    break
        except getpass.GetPassWarning:
            raise SystemExit("Cannot hide password input. Retry in an interactive terminal.") from None
        except (EOFError, KeyboardInterrupt):
            raise SystemExit("Setup cancelled. Run the installer again to resume.") from None
"""
    updated = source[:source.index("        password = prompt(")] + replacement + source[source.index("    # Publish only"):]
    if hashlib.sha256(updated.encode()).hexdigest() != "f1ab5611f8322662e465658c03a56de732902d17eca4242dc72b69819156c129":
        raise ValueError("Setup helper verification failed.")
    path.write_text(updated)


def resume_mac(apps, src):
    # RC1 copies apps before asking for the password. Never overwrite them.
    bundles = [apps / f"Desqlo {role}.app" for role in ("Agent", "Server", "Command Center")]
    if not any(app.exists() or app.is_symlink() for app in bundles):
        return False
    def owned(path):
        return not path.is_symlink() and path.stat().st_uid == os.getuid() and not path.stat().st_mode & 0o022

    for path in [apps, *bundles]:
        if not path.is_dir() or not owned(path):
            raise ValueError("Partial or unsafe Mac installation. Check ~/Applications before retrying.")
    for bundle in bundles[:2]:
        folder = bundle
        for component in ("Contents", "Resources", "bin"):
            folder /= component
            if not folder.is_dir() or not owned(folder):
                raise ValueError("Incomplete or unsafe application folder.")
        for name in ("desqlo-agent", "desqlo-server"):
            binary = folder / name
            if not binary.is_file() or not owned(binary) or checksum(binary) != checksum(src / name):
                raise ValueError("Existing Mac apps differ from this release. No apps replaced.")
    print("Resuming setup with matching Mac apps. No apps replaced.", flush=True)
    return True


def extract(archive, directory, root, single, headless):
    with tarfile.open(archive, "r:gz") as items:
        for item in items:
            path = PurePosixPath(item.name)
            if not path.parts or path.parts[0] != root or ".." in path.parts or path.is_absolute():
                raise ValueError("Unexpected archive path")
            if item.isdir():
                continue
            if not item.isfile():
                raise ValueError("Unexpected archive entry")
            if path.parent == PurePosixPath(root, "bin"):
                if single and path.name in ("desqlo-server", "aether-mcp"):
                    continue
                if path.name == "desqlo-agent-headless" and not headless:
                    continue
            dest = directory / path
            dest.parent.mkdir(parents=True, exist_ok=True)
            with items.extractfile(item) as src, dest.open("xb") as out:
                shutil.copyfileobj(src, out)
            dest.chmod(0o700 if item.mode & 0o111 else 0o600)


PANEL_VERSION = "panel-0.1.0-rc.1"
PANELS = {
    "aarch64-unknown-linux-gnu": "052447f41720c22179b6e699dafda6b4c6c498b48a19f8495769a49157813a79",
    "x86_64-unknown-linux-gnu": "d3c66a45e48d390682a2f11aa55e8b77414674a2728bbcaee53e22e91336f1d2",
    "aarch64-apple-darwin": "8dfeaacaf19e2d3c14a747398b0f013036f06cb7aa1454f2a422e8eb0cfc2a24",
    "x86_64-apple-darwin": "9349c4a8b68804ffe96727218586f718d766dc6717c8ed396b4567b72a99a63a",
}
CLOUDFLARED = {
    "cloudflared-darwin-amd64.tgz": "09d1bf18ac1659e14d008e4111be2e312b0227173ace39f96219c8e1fa3bf5a7",
    "cloudflared-darwin-arm64.tgz": "898c3fbb9660b56c1badc03e9cb978e9c503c206dc9ce611126da681de726d60",
    "cloudflared-linux-amd64": "55a73f40dfac9bee4a3bde83d8e8ff9364ba35816c4921adca949dc4fb9ba3ef",
    "cloudflared-linux-arm64": "113022beb797eb4bb1fa4a32f451aac7ea013dbfad1a55ee22b59c424bf2d373",
}


def atomic_install(src, dest):
    if dest.is_symlink() or dest.parent.is_symlink():
        raise ValueError("Refusing a linked program destination.")
    with tempfile.TemporaryDirectory(dir=dest.parent) as stage:
        tmp = Path(stage) / "program"
        shutil.copyfile(src, tmp)
        tmp.chmod(0o700)
        os.replace(tmp, dest)


def connector(folder, mac, cpu):
    managed = Path.home() / ".local/share/desqlo/connectors/cloudflared"
    if managed.is_file() or shutil.which("cloudflared"):
        return
    if input("Install the verified Cloudflare connector for your account? [y/N] ").lower() not in ("y", "yes"):
        raise ValueError("Install cloudflared or choose local access.")
    arch = "amd64" if cpu == "x86_64" else "arm64"
    name = f"cloudflared-darwin-{arch}.tgz" if mac else f"cloudflared-linux-{arch}"
    source = folder / name
    download(name, source, CLOUDFLARED[name], "https://github.com/cloudflare/cloudflared/releases/download/2026.12.0")
    if mac:
        with tarfile.open(source, "r:gz") as items:
            binary, = [m for m in items if m.isfile() and PurePosixPath(m.name).name == "cloudflared"]
            source = folder / "cloudflared"
            with items.extractfile(binary) as data, source.open("xb") as out:
                shutil.copyfileobj(data, out)
    managed.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    atomic_install(source, managed)


def panel_options():
    print("1  Local only (default)")
    print("2  Cloudflare Quick Tunnel · temporary URL, for testing")
    print("3  Cloudflare named tunnel · keep browser pairing across reconnects")
    choice = input("Gateway access [1]: ").strip() or "1"
    if choice == "1":
        return ["--local"]
    if choice == "2":
        return ["--quick"]
    if choice != "3":
        raise ValueError("Choose 1, 2 or 3.")
    host = input("Public hostname without https://: ").strip().lower()
    uuid = input("Locally managed tunnel UUID (never a token): ").strip().lower()
    label = r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?"
    if len(host) > 253 or not re.fullmatch(fr"{label}(?:\.{label})+", host) or host.endswith(".trycloudflare.com"):
        raise ValueError("Use a stable DNS hostname you control.")
    if not re.fullmatch(r"[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}", uuid):
        raise ValueError("Expected a tunnel UUID.")
    cred = Path.home() / ".cloudflared" / (uuid + ".json")
    if not cred.is_file() or cred.is_symlink() or cred.stat().st_uid != os.getuid() or cred.stat().st_mode & 0o077:
        raise ValueError("Expected a private local tunnel credential in ~/.cloudflared with mode 600.")
    return ["--named", host, uuid]


def install_panel(panel, mac):
    if not mac:
        dest = Path.home() / ".local/bin/desqlo-server-setup"
        if not (dest.parent / "desqlo-server").is_file() or not dest.is_file():
            raise ValueError("Install a per-user desktop pair first.")
        atomic_install(panel, dest)
        return [dest]
    app = Path.home() / "Applications/Desqlo Server.app"
    if app.is_symlink() or not (app / "Contents/Resources/bin/desqlo-server").is_file():
        raise ValueError("Install a per-user desktop pair first.")
    # Stage and verify the Server bundle separately. Never re-sign the Agent.
    with tempfile.TemporaryDirectory(dir=app.parent) as work:
        stage = Path(work) / app.name
        shutil.copytree(app, stage, symlinks=True)
        launch = stage / "Contents/MacOS/Desqlo"
        advanced = stage / "Contents/Resources/start-wizard.sh"
        if launch.is_symlink() or launch.parent.is_symlink() or (stage / "Contents").is_symlink():
            raise ValueError("Unexpected Server app layout.")
        if advanced.is_symlink() or advanced.parent.is_symlink():
            raise ValueError("Unexpected setup helper location.")
        if not advanced.is_file():
            if not launch.read_bytes().startswith(b"#!/bin/sh"):
                raise ValueError("Unrecognized Mac launcher. Keep the existing app.")
            launch.rename(advanced)
        atomic_install(panel, launch)
        sp.run(["/usr/bin/codesign", "--force", "--sign", "-", stage], check=True)
        sp.run(["/usr/bin/codesign", "--verify", "--strict", stage], check=True)
        original = Path(work) / "original.app"
        app.rename(original)
        try:
            stage.rename(app)
        except BaseException:
            original.rename(app)
            raise
    return ["/usr/bin/open", "-n", app, "--args"]


def handoff(helper):
    # RC1 starts the supervised pair forever. For native desktop setup, return
    # after verifying enrollment so the panel can take the server lock.
    if checksum(helper) != "a7e368c50fa45d7a59d80879a860b817b7e58ef5ddd12666412655cf025a938a":
        raise ValueError("Unexpected RC1 enrollment helper.")
    code = helper.read_text()
    start = code.index("        host = launch(")
    end = code.index('\n\nif __name__', start)
    helper.write_text(code[:start] + '        print("Enrollment verified. Opening Server.")\n' + code[end:])


def open_panel(panel, mac, options):
    launch = install_panel(panel, mac)
    if options and options[0] != "--local":
        print("Confirm Start tunnel in Desqlo Server. Use a named tunnel for permanent pairing.")
    print("Open Desqlo Agent to start view-only or paired MFA access. Remote control stays off until authorized.")
    if mac:
        sp.run([*launch, *options] if options else launch[:-1], check=True)
    else:
        sp.Popen([*launch, *options], start_new_session=True, stdin=sp.DEVNULL, stdout=sp.DEVNULL, stderr=sp.DEVNULL)


def main(mode):
    single, headless = mode in ("2", "4"), mode in ("3", "4")
    system = platform.system()
    mac = system == "Darwin"
    release = {} if mac else platform.freedesktop_os_release()
    version = tuple(map(int, release.get("VERSION_ID", "0").split(".")))
    display = os.environ.get("DISPLAY")
    wayland = bool(os.environ.get("WAYLAND_DISPLAY") or os.environ.get("XDG_SESSION_TYPE") == "wayland")
    machine = platform.machine()
    if mac and sp.run(["/usr/sbin/sysctl", "-n", "hw.optional.arm64"], capture_output=True).stdout.strip() == b"1":
        machine = "arm64"
    if not mac and machine == "aarch64" and sys.maxsize < 2**32:
        machine = "armv7l"
    suffix = target(system, machine, release.get("ID"), version, not headless, wayland)
    if not mac and not headless and not (display or wayland):
        raise ValueError("Open a desktop terminal or choose headless mode.")
    name = f"desqlo-{VERSION}-{suffix}"
    desktop = mode in ("1", "5")
    options = panel_options() if desktop else []
    if mode == "5":
        name = "Server controls"
    print("Selected", name, "·", "launcher only" if mode == "5" else "agent only" if single else "server and agent")
    print("Existing identities are preserved. Installation replaces matching Linux application files.")
    print("Linux uses APT for runtime dependencies. Public sharing requires local confirmation.")
    if input("Download and install? [y/N] ").lower() not in ("y", "yes"):
        return
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        if desktop:
            cpu = "x86_64" if machine == "x86_64" else "aarch64"
            asset = cpu + ("-apple-darwin" if mac else "-unknown-linux-gnu")
            panel = folder / asset
            download(asset, panel, PANELS[asset], f"{REPO}/releases/download/{PANEL_VERSION}")
            if options[0] != "--local":
                connector(folder, mac, cpu)
            if not mac:
                gtk = "libgtk-3-0t64" if "24.04" in suffix else "libgtk-3-0"
                if sp.run(["dpkg-query", "-W", gtk], stdout=sp.DEVNULL, stderr=sp.DEVNULL).returncode:
                    sp.run(["sudo", "apt-get", "update"], check=True)
                    sp.run(["sudo", "apt-get", "install", "-y", "--no-remove", gtk], check=True)
            if mode == "5":
                open_panel(panel, mac, [] if options == ["--local"] else options)
                return
        sums = folder / "SHA256SUMS"
        download("SHA256SUMS", sums, MANIFEST)
        filename = name + ".tar.gz"
        expected = [line.split()[0] for line in sums.read_text().splitlines()
                    if len(line.split()) == 2 and line.split()[1] == filename]
        if len(expected) != 1:
            raise ValueError("Missing or ambiguous release checksum.")
        archive = folder / filename
        download(filename, archive, expected[0])
        extract(archive, folder, name, single, headless)
        root = folder / name
        src = root / "bin"
        helper = root / "scripts/ubuntu_setup.py"
        binary = src / ("desqlo-agent-headless" if headless and not mac else "desqlo-agent")
        if not helper.is_file() or not binary.is_file() or (not single and not (src / "desqlo-server").is_file()):
            raise ValueError("Incomplete bundle.")
        update_prompt(root / "scripts/quickstart.py")
        if not mac and not headless:
            packages = ["python3-tk", "python3-qrcode", "procps", "libxkbcommon0", "libdbus-1-3", "xclip"]
            if "24.04" in suffix:
                packages.extend(["libpipewire-0.3-0t64", "wl-clipboard"])
            sp.run(["sudo", "apt-get", "update"], check=True)
            sp.run(["sudo", "apt-get", "install", "-y", "--no-remove", "--no-install-recommends", *packages], check=True)
        args = [sys.executable, "-B", "-E", "-s", helper, "--bin-dir", src]
        if headless:
            args.append("--headless")
        if not single:
            label = input("Computer name [this hostname]: ").strip() or platform.node().split(".")[0]
            if desktop:
                handoff(helper)
            else:
                print("Keep this terminal open. Ctrl+C stops the pair. Open http://localhost:8090 after pairing.")
            # The supervisor handles Ctrl+C and waits for both children to drain.
            # On resume run only the freshly verified binaries from the temporary bundle.
            if not mac or not resume_mac(Path.home() / "Applications", src):
                args.append("--install")
            supervisor = sp.Popen([*args, "--label=" + label])
            try:
                rc = supervisor.wait()
            except KeyboardInterrupt:
                rc = supervisor.wait()
            if rc:
                sys.exit(rc)
            if desktop:
                open_panel(panel, mac, options)
            return
        sp.run([*args, "--install-only"], check=True)
    app = Path.home() / "Applications/Desqlo Agent.app"
    if not headless:
        print("In Agent, enter your existing gateway URL and its one-time code.")
        sp.run(["open", app] if mac else [Path.home() / ".local/bin/desqlo-agent-setup"], check=True)
        return
    agent = app / "Contents/Resources/bin/desqlo-agent" if mac else Path.home() / ".local/bin/desqlo-agent"
    env = {k:v for k,v in os.environ.items() if not k.startswith("DESQLO_")}
    env["DESQLO_HOST_PROFILE"] = "observer"
    gateway = input("Trusted gateway HTTPS origin: ").strip().rstrip("/")
    from urllib.parse import urlsplit
    url = urlsplit(gateway)
    if url.scheme != "https" or not url.hostname or url.username is not None or url.path or url.query or url.fragment:
        raise ValueError("Enter an HTTPS origin without credentials or path.")
    token = getpass.getpass("One-time pairing code: ").strip()
    if not re.fullmatch(r"DESQLO_ENROLL_[a-f0-9]{48}", token):
        raise ValueError("Invalid pairing code.")
    sp.run([agent, "enroll", "--server", gateway, "--token-stdin"], input=token, text=True, env=env, check=True)
    print("Starting observer. Ctrl+C to stop. Restart with", agent, "run --headless", flush=True)
    os.execve(agent, [agent, "run", "--headless"], env)


if __name__ == "__main__":
    os.dup2(3, 0)
    os.close(3)
    sys.stdin = os.fdopen(0)
    try:
        main(sys.argv[1])
    except (OSError, ValueError, tarfile.TarError, sp.CalledProcessError) as exc:
        sys.exit(f"Installation stopped. {exc}")
    except (EOFError, KeyboardInterrupt):
        sys.exit(130)
PYTHON
}
bootstrap </dev/tty
