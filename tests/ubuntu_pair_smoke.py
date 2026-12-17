"""Use real Mac or Linux binaries with a temporary HOME, isolated gateway and synthetic login."""
import json
import os
from pathlib import Path
import selectors
import socket
import subprocess as sp
import sys
import tempfile
import time
from urllib.request import Request, build_opener, ProxyHandler

ROOT = Path(__file__).resolve().parents[1]
BIN = Path(sys.argv[1]).resolve()
DESKTOP = "--virtual-display" in sys.argv[2:]
with tempfile.TemporaryDirectory() as temp:
    home = Path(temp)
    env = dict(os.environ, HOME=temp, XDG_CONFIG_HOME=temp+"/.config", XDG_DATA_HOME=temp+"/.local/share",
               DESQLO_HOST_PROFILE="trusted-operator", DESQLO_DISCOVER_AGENTS="1")
    # Keep the build toolchain available while isolating all Desqlo state.
    env.setdefault("RUSTUP_HOME", str(Path.home() / ".rustup"))
    env.setdefault("CARGO_HOME", str(Path.home() / ".cargo"))
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    cmd = [sys.executable, str(ROOT / "scripts/ubuntu_setup.py"), "--port", str(port)]
    if not DESKTOP:
        cmd.append("--headless")
    state = home / ".local/share/desqlo/quickstart"
    config = home / ".config/desqlo-agent/config.json"
    if sys.platform == "darwin":
        config = home / "Library/Application Support/desqlo-agent/config.json"
    first = state / "first-login.txt"
    base = f"http://127.0.0.1:{port}"
    headers = {"Origin":f"http://localhost:{port}", "Content-Type":"application/json"}
    opener = build_opener(ProxyHandler({}))

    def request(path, data=None):
        return opener.open(Request(base+"/api/"+path, data, headers), timeout=5)

    sp.run(cmd + ["--check"], env=env, check=True)
    assert not state.exists()
    for attempt in range(2):
        options = ["--install", "--bin-dir", str(BIN), "--generate-password"] if not attempt else []
        child = sp.Popen(cmd + options, env=env, stdin=sp.DEVNULL, stdout=sp.PIPE, stderr=sp.STDOUT)
        try:
            logs = b""
            with selectors.DefaultSelector() as sel:
                sel.register(child.stdout, selectors.EVENT_READ)
                until = time.monotonic()+60
                while b"Observer started" not in logs and time.monotonic() < until:
                    if sel.select(1):
                        chunk = os.read(child.stdout.fileno(), 4096)
                        if not chunk:
                            break
                        logs += chunk
            if b"Observer started" not in logs:
                print("Setup failed. Exit code", child.poll(), "Output length",len(logs))
                raise RuntimeError("No observer")
            for path in [first, config, state / "gateway.db"]:
                assert path.stat().st_mode & 0o077 == 0
            password = first.read_text().strip()
            assert password.encode() not in logs and b"DESQLO_ENROLL_" not in logs
            if sys.platform == "darwin":
                for entry in ["Server", "Agent"]:
                    assert (home / f"Applications/Desqlo {entry}.app/Contents/MacOS/Desqlo").exists()
            else:
                agent = "desqlo-agent" if DESKTOP else "desqlo-agent-headless"
                for binary in ["desqlo-server", agent]:
                    assert os.access(home / ".local/bin" / binary, os.X_OK)
                for entry in ["Server", "Agent"]:
                    launcher = home / f".local/share/applications/one.desqlo.{entry}.desktop"
                    assert launcher.exists() == DESKTOP
                    if DESKTOP:
                        assert os.access(home / f".local/bin/desqlo-{entry.lower()}-setup", os.X_OK)
            with request("auth/login/password",json.dumps(dict(username="admin",password=password)).encode()) as r:
                headers["Cookie"] = r.headers["Set-Cookie"].split(";")[0]
            for _ in range(40):
                with request("devices") as r:
                    rows = json.load(r)
                if len(rows)==1 and rows[0]["online"]:
                    break
                time.sleep(.25)
            assert len(rows)==1 and rows[0]["online"]
            expected = {"desktop", "observer"} if DESKTOP else {"observer"}
            assert set(rows[0]["capabilities"]) == expected
            assert bool(rows[0]["displays"]) == DESKTOP
            if attempt:
                assert rows[0]["id"] == original
            original = rows[0]["id"]
            request("auth/logout",b"{}").close()
            del headers["Cookie"]
            assert sp.run(cmd + ["--check"],env=env,capture_output=True).returncode != 0
            if attempt:
                sp.run(cmd + ["--stop"], env=env, check=True)
                assert child.wait(timeout=15) == 0
        finally:
            child.terminate()
            child.wait(timeout=15)
        print("Verified installed programs, private login and one online observer, pass", attempt+1)
    assert sp.run(cmd+["--check","--port",str(8092 if port!=8092 else 8093)],env=env,capture_output=True).returncode != 0
    (state / "ubuntu-pair").unlink()
    assert sp.run(cmd+["--check"],env=env,capture_output=True).returncode != 0
    print("Rejected changed port and unrelated enrollment")
