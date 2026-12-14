#!/usr/bin/env python3
"""Run a temporary HTTPS gateway for an installed Desqlo desktop pair."""
import contextlib
import importlib.util
import json
import os
from pathlib import Path
import re
import select
import shutil
import signal
import socket
import subprocess as sp
import sys
import tempfile
import time

ORIGIN = rb"https://[a-z0-9-]+\.trycloudflare\.com(?=[\s|])"


def installed(home, role):
    if sys.platform == "darwin":
        ui = home / f"Applications/Desqlo {role.title()}.app/Contents/Resources"
        return ui / "bin" / ("desqlo-" + role), ui
    return home / ".local/bin" / ("desqlo-" + role), home / ".local/lib" / f"desqlo-{role}-ui"


def environment(role, home, ui):
    env = {k: v for k, v in os.environ.items() if not k.startswith(("DESQLO_", "TUNNEL_"))}
    env["RUST_LOG"] = "info"
    env["NO_PROXY"] = "localhost,127.0.0.1"
    if role == "gateway":
        env["DESQLO_REQUIRE_STEPUP"] = "true"
    elif role in ("observer", "paired-mfa"):
        env.update(DESQLO_HOST_PROFILE=role, DESQLO_DISCOVER_AGENTS="encrypted")
        if role == "paired-mfa":
            env["DESQLO_OPERATOR_KEY_FILE"] = str(home / ".local/share/desqlo/operator/browser.json")
            env["DESQLO_TOOL_SETUP"] = str(ui / "tool_setup.py")
            for name in ("AGENT_WORKSPACE", "AGENT_BIN_DIR", "AGENT_BIN_DIRS", "AGENT_ALLOW", "TOOL_ALLOW"):
                key = "DESQLO_" + name
                if key in os.environ:
                    env[key] = os.environ[key]
    elif role != "tunnel":
        raise ValueError("Unknown launch role.")
    return env


def stop(child):
    if child.poll() is None:
        child.terminate()
        try:
            child.wait(timeout=10)
        except sp.TimeoutExpired:
            child.kill()
            child.wait()


def wait_for(child, log, pattern, seconds):
    deadline = time.monotonic() + seconds
    offset = 0
    tail = b""
    while time.monotonic() < deadline and child.poll() is None:
        data = os.pread(log.fileno(), 8192, offset)
        offset += len(data)
        tail = (tail + data)[-16384:]
        match = re.search(pattern, tail)
        if match:
            return match[0].decode()
        time.sleep(.1)
    raise ValueError("Startup failed. Check cloudflared connectivity, gateway port and agent enrollment.")


def launch(stack, args, env, pattern):
    log = stack.enter_context(tempfile.TemporaryFile())
    child = sp.Popen(args, stdin=sp.DEVNULL, stdout=log, stderr=sp.STDOUT,
                     env=env, start_new_session=True)
    stack.callback(stop, child)
    return child, wait_for(child, log, pattern, 60)


def main(tty):
    if os.getuid() == 0 or not (sys.platform == "darwin" or sys.platform.startswith("linux")):
        raise ValueError("Use a regular desktop account on macOS or Linux.")
    home = Path.home()
    server, ui = installed(home, "server")
    agent, agent_ui = installed(home, "agent")
    folder = home / ".local/share/desqlo/quickstart"
    db, marker = folder / "gateway.db", folder / "ubuntu-pair"
    config = home / "Library/Application Support" if sys.platform == "darwin" else Path(os.getenv("XDG_CONFIG_HOME") or home / ".config")
    cfg = config / "desqlo-agent/config.json"
    helper = ui / "quickstart.py"
    if not all(p.is_file() for p in (server, agent, helper, db, marker, cfg)):
        raise ValueError("Finish a local desktop pair with installer option 1 first.")
    for item in (ui, helper, server, agent):
        if item.is_symlink() or item.stat().st_uid != os.getuid() or item.stat().st_mode & 0o022:
            raise ValueError("Use the private per-user installation.")
    spec = importlib.util.spec_from_file_location("quickstart", helper)
    setup = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(setup)
    for path in (folder, db, marker, cfg.parent, cfg):
        setup.private(path)
    port, fingerprint = marker.read_text().splitlines()
    if not port.isascii() or not port.isdecimal() or not 1024 <= int(port) <= 65535:
        raise ValueError("Invalid enrollment port.")
    local = "127.0.0.1:" + port
    if json.loads(cfg.read_text()).get("server_url") != "http://" + local:
        raise ValueError("This agent is enrolled elsewhere. No changes made.")
    base = [agent, "--config", cfg]
    observer = environment("observer", home, agent_ui)
    if sp.check_output([*base, "fingerprint"], env=observer, text=True, timeout=10).strip() != fingerprint:
        raise ValueError("Device identity changed. Check enrollment locally.")
    cloud = shutil.which("cloudflared")
    if not cloud:
        raise ValueError("Install cloudflared first. See the Desqlo networking guide.")
    if any((home / ".cloudflared" / name).exists() for name in ("config.yml", "config.yaml")):
        raise ValueError("Existing Cloudflare configuration detected. Use your named tunnel instead.")
    if setup.local_state("agent") != "Stopped" or setup.local_state("server") != "Stopped":
        raise ValueError("Stop the local pair before sharing.")
    print("This temporarily exposes the gateway and its enrolled devices over HTTPS.")
    print("Viewers can see sensitive pixels. Only pair a browser you control. A new URL requires new browser pairing.")
    print("Type SHARE to start, or Enter to cancel.", flush=True)
    if tty.readline().strip() != "SHARE":
        return
    with contextlib.ExitStack() as stack:
        owner = setup.LocalProcess("server")
        stack.callback(owner.close)
        with socket.socket() as guard:
            guard.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            guard.bind(("127.0.0.1", int(port)))
            guard.listen(1)
            tunnel, origin = launch(stack, [cloud, "tunnel", "--no-autoupdate", "--url", "http://" + local],
                                    environment("tunnel", home, ui),
                                    ORIGIN)
        gateway_stack = stack.enter_context(contextlib.ExitStack())

        def gateway():
            return launch(gateway_stack, [server, "--db", db, "serve", "--listen", local,
                                  "--rp-id", origin[8:], "--rp-origin", origin],
                          environment("gateway", home, ui), b"desqlo-server listening on ")[0]

        server_process = gateway()
        print("Test URL", origin, "\nDevice fingerprint", fingerprint)
        print("v  Start view-only to verify the fingerprint and copy Operator key after disconnecting.")
        print("s  Stop agent before Browser access and QR setup in the local Agent app.")
        print("m  Start with MFA. Choose Unlock control in the paired browser for full user-level access.")
        print("r  Restart gateway only, keeping this URL.   q  End test.", flush=True)
        host = stack.enter_context(contextlib.ExitStack())
        child = control = None
        while not owner.requested():
            if tunnel.poll() is not None or server_process.poll() is not None:
                raise ValueError("Gateway or tunnel exited. Test stopped.")
            if child and (child.poll() is not None or control.requested()):
                host.close()
                child = None
                print("Agent stopped.", flush=True)
            if not select.select([tty], [], [], .4)[0]:
                continue
            line = tty.readline()
            cmd = line.strip().lower()
            if not line or cmd == "q":
                break
            if cmd == "r":
                gateway_stack.close()
                server_process = gateway()
                print("Reload the same URL and unlock again.", flush=True)
            elif cmd == "s":
                host.close()
                child = None
                print("Script agent stopped. Stop all other capture before showing a QR.", flush=True)
            elif cmd in ("v", "m"):
                if child or setup.local_state("agent") != "Stopped":
                    print("Stop the active agent first.", flush=True)
                    continue
                if cmd == "m":
                    pin = home / ".local/share/desqlo/operator/browser.json"
                    if not pin.is_file():
                        print("Pair through Browser access first.", flush=True)
                        continue
                    setup.private(pin.parent)
                    setup.private(pin)
                control = setup.LocalProcess("agent")
                host.callback(control.close)
                env = observer if cmd == "v" else environment("paired-mfa", home, agent_ui)
                child, _ = launch(host, [*base, "run"], env, b"authenticated as device")
                print("View only" if cmd == "v" else "MFA ready. Verify Operator until after unlock.", flush=True)


if __name__ == "__main__":
    os.umask(0o077)
    def cancel(*_):
        raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, cancel)
    signal.signal(signal.SIGHUP, cancel)
    try:
        with open("/dev/tty") as terminal:
            main(terminal)
    except KeyboardInterrupt:
        print("Test stopped.")
    except (OSError, ValueError, sp.SubprocessError) as exc:
        sys.exit(f"Test stopped. {exc}")
