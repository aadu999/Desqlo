#!/usr/bin/env python3
"""Install and pair one personal macOS or Linux gateway and observer, then supervise both."""
import argparse
import contextlib
import fcntl
import getpass
import json
import os
from pathlib import Path
import secrets
import selectors
import signal
import socket
import subprocess as sp
import sys
import time

import quickstart

MAC = sys.platform == "darwin"
ROOT = Path(__file__).resolve().parents[1]


def stop(child):
    if child.poll() is None:
        child.terminate()
        try:
            child.wait(timeout=6)
        except sp.TimeoutExpired:
            child.kill()
            child.wait()


def ready(child, marker, timeout=30):
    # Consume the child's own readiness message. Never forward raw logs to callers.
    deadline = time.monotonic() + timeout
    buf = b""
    with selectors.DefaultSelector() as selector:
        selector.register(child.stdout, selectors.EVENT_READ)
        while time.monotonic() < deadline and child.poll() is None:
            if selector.select(.5):
                chunk = os.read(child.stdout.fileno(), 4096)
                if not chunk:
                    break
                buf = (buf + chunk)[-8192:]
                if marker in buf:
                    return
    raise SystemExit("Startup failed. Check the port, enrollment, build and graphical session.")


def supervise(children, controls):
    with selectors.DefaultSelector() as selector:
        for child in children:
            selector.register(child.stdout, selectors.EVENT_READ)
        while all(c.poll() is None for c in children):
            if any(control.requested() for control in controls):
                return
            for key, _ in selector.select(.25):
                if not os.read(key.fd, 16384):
                    selector.unregister(key.fd)
    raise SystemExit("A Desqlo process stopped. Both processes are closing.")


def os_release():
    import platform
    if MAC:
        return None
    info = platform.freedesktop_os_release()
    return info.get("VERSION_ID") if info.get("ID") == "ubuntu" else None


def install(args):
    src = args.bin_dir
    if not src:
        if os.getenv("CARGO_TARGET_DIR"):
            raise SystemExit("Unset CARGO_TARGET_DIR or supply --bin-dir explicitly.")
        cmd = ["cargo", "build", "--locked", "--release", "-p", "desqlo-server", "-p", "desqlo-agent"]
        if args.headless:
            cmd.append("--no-default-features")
        elif os_release() == "22.04":
            cmd.extend(["--no-default-features", "--features", "desqlo-agent/desktop"])
        sp.run(cmd, cwd=ROOT, check=True)
        src = ROOT / "target/release"
    agent_name = "desqlo-agent-headless" if args.headless and (src / "desqlo-agent-headless").is_file() else "desqlo-agent"
    for exe in ((agent_name,) if args.install_only else ("desqlo-server", agent_name)):
        if not os.access(src / exe, os.X_OK):
            raise SystemExit(f"Missing executable {src / exe}")
    if not args.headless and not json.loads(sp.check_output([src / "desqlo-agent", "inspect"]))["desktop"]:
        raise SystemExit("This agent has no desktop support. Choose --headless or a desktop build.")
    options = ["--agent-only"] if args.install_only else []
    if MAC:
        sp.run([sys.executable, ROOT / "scripts/install_macos.py", "--bin-dir", src, *options], check=True)
    else:
        installer = ROOT / "install-desktop.sh"
        if not installer.is_file():
            installer = ROOT / "packaging/linux/install-desktop.sh"
        if agent_name.endswith("-headless"):
            options.append("--headless")
        sp.run(["sh", installer, "--bin-dir", src, *options], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="read-only preflight")
    mode.add_argument("--stop", action="store_true", help="stop this user's supervised pair")
    mode.add_argument("--install-only", action="store_true", help="install launchers for pairing with an existing gateway")
    mode.add_argument("--install", action="store_true", help="build locked source and register per-user apps")
    parser.add_argument("--bin-dir", type=Path, help="use a verified server and agent instead of compiling")
    parser.add_argument("--generate-password", action="store_true", help="create a private first-login file on initial setup")
    parser.add_argument("--headless", action="store_true", help="do not capture a desktop")
    parser.add_argument("--port", type=int, default=8090)
    parser.add_argument("--label", default="Mac" if MAC else "Ubuntu")
    args = parser.parse_args()
    if sys.platform not in ("linux", "darwin") or os.getuid() == 0:
        parser.error("Run as the regular desktop user, without sudo.")
    if not 1024 <= args.port <= 65535 or not args.label.strip() or len(args.label.encode()) > 80 or not args.label.isprintable():
        parser.error("Use port 1024–65535 and a printable device name of up to 80 bytes.")
    os.umask(0o077)
    if args.stop:
        for role in ("agent", "server"):
            if quickstart.local_state(role) == "Paired":
                quickstart.local_state(role, stop_if="Paired")
                print("Stopping the supervised pair.")
                return
        print("No supervised pair running.")
        return
    if args.install_only:
        install(args)
        return
    home = Path.home()
    folder = home / ".local/share/desqlo/quickstart"
    config_home = home / "Library/Application Support" if MAC else Path(os.environ.get("XDG_CONFIG_HOME") or home / ".config")
    cfg = config_home / "desqlo-agent/config.json"
    if not cfg.is_absolute():
        parser.error("XDG_CONFIG_HOME must be absolute.")
    db = folder / "gateway.db"
    marker = folder / "ubuntu-pair"
    password_file = folder / "first-login.txt"
    for path in (folder, db, cfg.parent, cfg, marker):
        if path.exists() or path.is_symlink():
            quickstart.private(path)
    local = f"http://127.0.0.1:{args.port}"
    origin = f"http://localhost:{args.port}"
    print(f"Gateway {origin} · {db} · Agent {cfg}", flush=True)
    if cfg.exists() or marker.exists():
        if not (cfg.is_file() and db.is_file() and marker.is_file()):
            parser.error("Existing or incomplete pairing. Use the original installation. No identity was replaced.")
        if marker.read_text().splitlines()[:1] != [str(args.port)]:
            parser.error("Restart with the original pairing port.")
    with socket.socket() as sock:
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        sock.bind(("127.0.0.1", args.port))
    if not args.headless and os_release() == "22.04" and (os.getenv("WAYLAND_DISPLAY") or os.getenv("XDG_SESSION_TYPE") == "wayland"):
        parser.error("Ubuntu 22.04 needs Ubuntu on Xorg. Log out and use the login gear menu, or specify --headless.")
    display = MAC or os.getenv("DISPLAY") or os.getenv("WAYLAND_DISPLAY")
    if args.check:
        print("Existing pair" if cfg.exists() else "New pair", "· desktop session" if display else "· no display, use --headless")
        return
    if not args.headless and not display:
        parser.error("Open a desktop terminal or specify --headless.")
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    quickstart.private(folder)
    with contextlib.ExitStack() as stack:
        lock = stack.enter_context((folder / "ubuntu.lock").open("a"))
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        if args.install:
            install(args)
        controls = []
        for role in ("server", "agent"):
            control = quickstart.LocalProcess(role, paired=True)
            stack.callback(control.close)
            controls.append(control)
        installed = home / "Applications/Desqlo Agent.app/Contents/Resources/bin" if MAC else home / ".local/bin"
        directory = installed if args.install or not args.bin_dir else args.bin_dir.resolve()
        for name in ("desqlo-server", "desqlo-agent"):
            if not os.access(directory / name, os.X_OK):
                parser.error(f"Missing {name}. Use --install first or supply --bin-dir.")
        server = directory / "desqlo-server"
        agent = [directory / "desqlo-agent", "--config", cfg]
        env = {k:v for k,v in os.environ.items() if not k.startswith("DESQLO_")}
        env.update(DESQLO_REQUIRE_STEPUP="true", DESQLO_HOST_PROFILE="observer",
                   DESQLO_DISCOVER_AGENTS="encrypted", RUST_LOG="info", NO_PROXY="localhost,127.0.0.1",
                   no_proxy="localhost,127.0.0.1")
        if not db.exists() and args.generate_password:
            password = secrets.token_urlsafe(30)
            with password_file.open("x") as out:
                out.write(password + "\n")
            print(f"Owner only. Store the generated password in a password manager and remove {password_file}", flush=True)
            try:
                quickstart.initialize(server, folder, lambda _: password)
            except BaseException:
                if not db.exists():
                    password_file.unlink(missing_ok=True)
                raise
            finally:
                del password
        else:
            quickstart.initialize(server, folder)

        def launch(command, message):
            child = sp.Popen(command, env=env, stdin=sp.DEVNULL, stdout=sp.PIPE,
                             stderr=sp.STDOUT, start_new_session=True)
            stack.callback(child.stdout.close)
            stack.callback(stop, child)
            ready(child, message)
            return child
        gateway = launch([server, "--db", db, "serve", "--listen", f"127.0.0.1:{args.port}",
                          "--rp-id", "localhost", "--rp-origin", origin], b"desqlo-server listening on ")
        if not cfg.exists():
            cfg.parent.mkdir(parents=True, mode=0o700, exist_ok=True)
            quickstart.private(cfg.parent)
            token = sp.check_output([server, "--db", db, "add-device", "--pair", args.label], env=env)
            if gateway.poll() is not None:
                raise SystemExit("Gateway stopped before enrollment.")
            sp.run([*agent, "enroll", "--server", local, "--token-stdin", "--name", args.label],
                   env=env, input=token, stdout=sp.DEVNULL, check=True, timeout=30)
            del token
            fingerprint = sp.check_output([*agent, "fingerprint"], env=env, text=True).strip()
            with marker.open("x") as out:
                out.write(f"{args.port}\n{fingerprint}\n")
        fingerprint = sp.check_output([*agent, "fingerprint"], env=env, text=True).strip()
        if marker.read_text().splitlines() != [str(args.port), fingerprint]:
            raise SystemExit("Enrollment changed. Refusing to start a different identity.")
        host = launch([*agent, "run"] + (["--headless"] if args.headless else []), b"authenticated as device")
        print(f"Observer started. Open {origin} as admin. Match fingerprint {fingerprint}. Ctrl+C stops both.", flush=True)
        supervise([gateway, host], controls)


if __name__ == "__main__":
    def shutdown(*_):
        raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, shutdown)
    try:
        main()
    except KeyboardInterrupt:
        pass
    except OSError as exc:
        raise SystemExit(f"Setup stopped ({exc.strerror}). Check the port and file permissions in docs/ubuntu.md.") from None
    except (ValueError, sp.SubprocessError, getpass.GetPassWarning, EOFError) as exc:
        raise SystemExit(f"Setup stopped ({type(exc).__name__}). See docs/ubuntu.md for recovery.") from None
