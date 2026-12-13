"""Local Linux workspace sessions. The wizard never sends launch commands over the network."""
import fcntl
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import signal
import subprocess
import sys
import tempfile
import time

import quickstart

SIZES = ("1280x720", "1600x900", "1920x1080")
TOOLS = ("codex", "claude", "copilot", "opencode", "freehand", "antigravity", "gemini")
NAME = re.compile(r"[a-z][a-z0-9-]{0,31}")
DESKTOP = Path(__file__).resolve().with_name("virtual-desktop.sh")


def base():
    return Path.home() / ".local/share/desqlo/workspaces"


def folder(name, create=False):
    if not NAME.fullmatch(name):
        raise ValueError("Use up to 32 lowercase letters, numbers or hyphens. Start with a letter.")
    path = base() / name
    for part in (base(), path):
        if create:
            part.mkdir(mode=0o700, parents=True, exist_ok=True)
        quickstart.private(part)
    return path


def names():
    if not base().exists():
        return []
    quickstart.private(base())
    return sorted(p.name for p in base().iterdir() if NAME.fullmatch(p.name)
                  and not p.is_symlink() and p.is_dir() and (p / "identity/config.json").is_file())


def identity(name):
    path = folder(name, create=True) / "identity"
    path.mkdir(mode=0o700, exist_ok=True)
    quickstart.private(path)
    return path / "config.json"


def lock(path):
    fd = os.open(path / "lock", os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        os.close(fd)
        raise
    return fd


def status(name):
    path = folder(name)
    try:
        os.close(lock(path))
        return None
    except BlockingIOError:
        try:
            data = json.loads((path / "session.json").read_text())
            if (not isinstance(data, dict) or not re.fullmatch(r"[0-9a-f]{24}", str(data.get("id")))
                    or data.get("state") not in ("Starting", "Running", "Stopping")
                    or data.get("size") not in SIZES or data.get("tool") not in ("", *TOOLS)):
                raise ValueError("Invalid workspace status.")
            return data
        except FileNotFoundError:
            return {"state": "Starting"}


def stop(name):
    current = status(name)
    if not current or not current.get("id"):
        raise ValueError("No running session. Refresh the workspace list.")
    # A stop request never targets a user-supplied PID or a subsequent session.
    try:
        with (folder(name) / ("stop-" + str(current["id"]))).open("xb"):
            pass
    except FileExistsError:
        pass


def environment(path, agent):
    home = path / "home"
    for p in (home, home / "Projects"):
        p.mkdir(mode=0o700, exist_ok=True)
        quickstart.private(p)
    # Only carry executable search paths. Never inherit a physical display, agent
    # socket, login bus, provider secrets, or a trusted-operator override.
    search = os.pathsep.join(p for p in os.get_exec_path() if os.path.isabs(p)) or os.defpath
    return dict(HOME=str(home), PATH=search, LANG="C.UTF-8",
                XDG_CONFIG_HOME=str(home / ".config"), XDG_CACHE_HOME=str(home / ".cache"),
                XDG_DATA_HOME=str(home / ".local/share"), XDG_STATE_HOME=str(home / ".local/state"),
                DESQLO_AGENT_CONFIG=str(path / "identity/config.json"),
                DESQLO_AGENT_BIN=str(agent), DESQLO_HOST_PROFILE="observer")


def start(name, agent, size, tool=""):
    if size not in SIZES or (tool and tool not in TOOLS):
        raise ValueError("Choose a supported resolution and launcher.")
    path = folder(name)
    if not DESKTOP.is_file():
        raise ValueError("Install the Linux desktop bundle to use workspaces.")
    env = environment(path, agent)
    quickstart.private(identity(name))
    for binary in ("xvfb-run", "Xvfb", "xauth", "dbus-run-session", "xfce4-session", "python3"):
        if not shutil.which(binary, path=env["PATH"]):
            raise ValueError("Missing desktop component · " + binary)
    if tool:
        if not shutil.which(tool, path=env["PATH"]) or not shutil.which("xfce4-terminal", path=env["PATH"]):
            raise ValueError("Install the selected launcher and xfce4-terminal first.")
        env["DESQLO_WORKSPACE_TOOL"] = tool
    if not json.loads(subprocess.check_output([agent, "inspect"], env=env, timeout=10))["desktop"]:
        raise ValueError("This binary has no desktop capture. Install the full Linux agent.")
    try:
        fd = lock(path)
    except BlockingIOError:
        raise ValueError("This workspace is already running.") from None
    try:
        (path / "session.json").unlink(missing_ok=True)
        return subprocess.Popen([sys.executable, "-B", str(Path(__file__).resolve()), str(fd),
                                 str(path), size], cwd=path / "home/Projects", env=env,
                                pass_fds=(fd,), start_new_session=True,
                                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    finally:
        os.close(fd)


def supervise(fd, path, size):
    os.umask(0o077)
    session = secrets.token_hex(12)
    request = path / ("stop-" + session)
    state = path / "session.json"

    def publish(phase):
        pending = path / ("state-" + session)
        pending.write_text(json.dumps(dict(id=session, state=phase, size=size,
                                           tool=os.environ.get("DESQLO_WORKSPACE_TOOL", ""))))
        pending.replace(state)

    def end(*_):
        raise SystemExit

    signal.signal(signal.SIGTERM, end)
    signal.signal(signal.SIGHUP, end)
    with tempfile.TemporaryDirectory(prefix="desqlo-") as runtime:
        publish("Starting")
        proc = subprocess.Popen([str(DESKTOP), size], start_new_session=True,
                                env=dict(os.environ, XDG_RUNTIME_DIR=runtime, TMPDIR=runtime, DESQLO_NAMED_WORKSPACE="1"))
        try:
            while proc.poll() is None and not request.exists():
                if (Path(runtime) / "ready").exists():
                    publish("Running")
                    break
                time.sleep(.25)
            while proc.poll() is None and not request.exists():
                time.sleep(.5)
        finally:
            requested = request.exists()
            publish("Stopping")
            if proc.poll() is None:
                try:
                    os.killpg(proc.pid, signal.SIGINT)
                    proc.wait(timeout=8)
                except subprocess.TimeoutExpired:
                    os.killpg(proc.pid, signal.SIGKILL)
                    proc.wait()
                except ProcessLookupError:
                    pass
            request.unlink(missing_ok=True)
            state.unlink(missing_ok=True)
            os.close(fd)
        if not requested and proc.returncode:
            raise SystemExit(1)


if __name__ == "__main__":
    supervise(int(sys.argv[1]), Path(sys.argv[2]), sys.argv[3])
