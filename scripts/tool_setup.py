#!/usr/bin/env python3
"""Local engineering tool inventory and operator-reviewed, per-user installs."""
import os
import json
import time
import tempfile
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import threading
import uuid
import webbrowser

TOKEN_REPO = "https://github.com/microsoft/TokenEconomizer"
TOKEN_REV = "7993da53b42288263e2837c96707a2fc30f90066"
# Fixed destinations only. Neither project contents nor inventory supply commands.
PACKAGES = {
    "freehand": ("uv", "freehand-ai"),
    "codex": ("npm", "@openai/codex"),
    "copilot": ("npm", "@github/copilot"),
    "opencode": ("npm", "opencode-ai"),
    "gemini": ("npm", "@google/gemini-cli"),
    "ruff": ("uv", "ruff"),
    "prettier": ("npm", "prettier"),
    "typescript": ("npm", "typescript"),
}
GUIDES = {
    "git": "https://git-scm.com/downloads",
    "uv": "https://docs.astral.sh/uv/getting-started/installation/",
    "npm": "https://nodejs.org/en/download",
    "claude": "https://code.claude.com/docs/en/setup",
    "agy": "https://antigravity.google/",
    "cargo": "https://rustup.rs/",
    "docker": "https://docs.docker.com/get-started/get-docker/",
    "freehand": "https://github.com/microsoft/FreeHand",
}
CLIENTS = {"codex": "Codex", "claude": "Claude Code", "copilot": "GitHub Copilot",
           "opencode": "OpenCode (experimental)", "agy": "Antigravity (experimental)"}
CHECKS = {"pyproject.toml": ("uv", "ruff"), "requirements.txt": ("uv", "ruff"),
          "package.json": ("npm", "prettier"), "tsconfig.json": ("npm", "typescript"),
          "Cargo.toml": ("cargo",), "Dockerfile": ("docker",)}


def location(tool):
    name = "tsc" if tool == "typescript" else tool
    # Ignore relative PATH entries such as the current project.
    dirs = [p for p in os.get_exec_path() if os.path.isabs(p)]
    dirs.append(str(Path.home() / ".local/bin"))
    # Extra discovery directories must not widen package manager lookup.
    if tool in (*CLIENTS, "gemini", "freehand"):
        dirs.extend(str(Path.home() / suffix) for suffix in (".opencode/bin", ".bun/bin", ".npm-global/bin", ".cargo/bin"))
        if sys.platform == "darwin":
            dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS", "/Applications/Codex.app/Contents/Resources"])
    return shutil.which(name, path=os.pathsep.join(dirs))


def inventory(project=None):
    recommended = {"git"}
    if project:
        for marker, tools in CHECKS.items():
            if (project / marker).is_file():
                recommended.update(tools)
    found = {key: location(key) for key in dict.fromkeys([*GUIDES, *PACKAGES])}
    if not any(found[k] for k in (*CLIENTS, "freehand", "gemini")):
        recommended.update(["uv", "freehand"])
    return found, recommended


def base():
    return Path.home() / ".local/share/desqlo/tool-installs"


def plan(key, found):
    def require(name):
        if not found.get(name):
            raise ValueError(f"Install {name} first, then rescan.")
        return found[name]

    if key in PACKAGES:
        manager, package = PACKAGES[key]
        if found[key]:
            raise ValueError("Already detected. Use your existing installation manager to update it.")
        if manager == "npm":
            return [[require(manager), "install", "--global", "--prefix", str(Path.home()/".local"),
                     "--registry=https://registry.npmjs.org", package+"@latest"]]
        return [[require(manager), "tool", "install", "--default-index", "https://pypi.org/simple", package]]
    if not key.startswith("token/") or key[6:] not in CLIENTS:
        raise ValueError("Use the official installation guide for this tool.")
    client = key[6:]
    binary, git = require(client), require("git")
    if sys.version_info < (3, 10) or not location("python3"):
        raise ValueError("TokenEconomizer requires Python 3.10 or newer on PATH.")
    dest = base() / (client + "-" + uuid.uuid4().hex)
    steps = [[git, "clone", "--no-checkout", TOKEN_REPO+".git", str(dest)],
             [git, "-C", str(dest), "checkout", "--detach", TOKEN_REV]]
    if client == "opencode":
        link = Path.home()/".config/opencode/plugins/tokeneconomizer.ts"
        if link.exists() or link.is_symlink():
            raise ValueError("Existing OpenCode plugin path. Review it before changing the installation.")
        steps.extend([["/bin/mkdir", "-p", str(link.parent)],
                      ["/bin/ln", "-s", str(dest/"plugin/opencode/tokeneconomizer.ts"), str(link)]])
    elif client == "agy":
        out = dest/"dist/marketplace"
        steps.extend([[sys.executable, str(dest/"scripts/build_plugin.py"), "--out", str(out)],
                      [binary, "plugin", "install", str(out/"tokeneconomizer")]])
    else:
        steps.extend([[binary, "plugin", "marketplace", "add", str(dest)],
                      [binary, "plugin", "add" if client == "codex" else "install",
                       "tokeneconomizer@tokeneconomizer"]])
    return steps


def private_folder():
    if os.geteuid() == 0:
        raise ValueError("Run setup as your regular desktop user.")
    folder = base()
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    info = folder.lstat()
    if folder.is_symlink() or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise ValueError("Tool installation directory must be private and owned by you.")
    return folder


def install(key, steps, progress=None):
    folder = private_folder()
    env = {k:v for k,v in os.environ.items() if k in {
        "HOME", "USER", "LANG", "LC_ALL", "TMPDIR", "SHELL", "HTTPS_PROXY", "HTTP_PROXY", "NO_PROXY"}}
    env.update(PATH=os.pathsep.join([p for p in os.get_exec_path() if os.path.isabs(p)] +
                                    [str(Path.home()/".local/bin")]),
               GIT_TERMINAL_PROMPT="0", UV_TOOL_BIN_DIR=str(Path.home()/".local/bin"))
    for index, argv in enumerate(steps, 1):
        if progress:
            progress(index)
        try:
            subprocess.run(argv, cwd=folder, env=env, stdin=subprocess.DEVNULL,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=300, check=True)
        except (OSError, subprocess.SubprocessError) as exc:
            raise ValueError(f"Step {index} failed ({type(exc).__name__}). Earlier steps may remain. "
                             "Check the official guide and retry after reviewing local changes.") from exc
    if key.startswith("token/"):
        client = key[6:]
        receipt = folder / (client+".installed")
        staging = folder / uuid.uuid4().hex
        with staging.open("x", encoding="utf-8") as record:
            record.write(steps[0][-1])
        staging.replace(receipt)


def recorded(client):
    receipt = base() / (client + ".installed")
    try:
        if receipt.is_symlink() or not receipt.is_file() or receipt.stat().st_size > 4096:
            return False
        dest = Path(receipt.read_text(encoding="utf-8"))
        return dest.parent == base() and dest.is_dir()
    except (ValueError, OSError):
        return False


def history():
    path = base() / "web-activity.json"
    if not path.exists():
        return []
    private_folder()
    if path.is_symlink() or not path.is_file() or path.stat().st_size > 8192:
        raise ValueError("Check the host activity file.")
    entries = json.loads(path.read_bytes())
    if not isinstance(entries, list) or len(entries) > 25:
        raise ValueError("Invalid host activity.")
    for item in entries:
        if (not isinstance(item, dict) or set(item) != {"time", "key", "result"}
                or not isinstance(item["time"], int) or not isinstance(item["key"], str)
                or not isinstance(item["result"], str)):
            raise ValueError("Invalid host activity.")
    return entries


def save_history(entries):
    folder = private_folder()
    with tempfile.NamedTemporaryFile(dir=folder, mode="w", delete=False) as tmp:
        try:
            json.dump(entries, tmp)
            tmp.flush()
            os.fsync(tmp.fileno())
            os.replace(tmp.name, folder / "web-activity.json")
        finally:
            Path(tmp.name).unlink(missing_ok=True)


class WebSession:
    """One helper per encrypted session. Browser input never supplies paths or argv."""
    def __init__(self):
        self.pending = None
        self.allowed = set(os.getenv("DESQLO_TOOL_ALLOW", "").split(","))
        project = Path(os.getenv("DESQLO_AGENT_WORKSPACE", ""))
        self.project = project if project.is_absolute() and project.is_dir() else None
        self.history = history()
        self.configured = False

    def catalog(self):
        found, needed = inventory(self.project)
        rows = []
        for name, path in found.items():
            manager = PACKAGES[name][0] if name in PACKAGES else None
            reason = ("Detected" if path else "Manual setup" if not manager else
                      "Host restricted" if name not in self.allowed else
                      "Needs " + manager if not found[manager] else "")
            rows.append(dict(key=name, name=name, reason=reason, recommended=name in needed))
        for client, title in CLIENTS.items():
            if not found[client]:
                continue
            key = "token/" + client
            reason = ("Setup recorded" if recorded(client) else
                      "Host restricted" if key not in self.allowed else
                      "Needs git" if not found["git"] else "")
            rows.append(dict(key=key, name="TokenEconomizer · " + title, reason=reason, recommended=True))
        if "configure/freehand" in self.allowed:
            reason = ("Saved" if self.configured else "Needs FreeHand" if not found["freehand"] else
                      "Needs host project" if not self.project else "")
            rows.append(dict(key="configure/freehand", name="Save FreeHand project", reason=reason))
        return found, rows

    def handle(self, request, report=None):
        pending, self.pending = self.pending, None
        if not isinstance(request, dict):
            raise ValueError("Invalid request")
        if report and request == {"op": "scan"}:
            report({"phase":"Checking installed tools and plugin requirements"})
        found, rows = self.catalog()
        available = {row["key"] for row in rows if not row["reason"]}
        if request == {"op": "scan"}:
            return {"tools": rows, "history": self.history}
        if request.keys() == {"op", "keys"} and request["op"] == "plan":
            keys = request["keys"]
            if (not isinstance(keys, list) or not 1 <= len(keys) <= 12 or
                    not all(isinstance(k, str) and k in available for k in keys) or
                    len(set(keys)) != len(keys)):
                raise ValueError("Select available tools permitted by this host.")
            jobs = []
            preview = []
            for key in keys:
                if key == "configure/freehand":
                    steps = []
                    preview.append("Save FreeHand launcher " + ascii(found["freehand"]) +
                                   " and project " + ascii(str(self.project)) + " in the local profile.")
                else:
                    steps = plan(key, found)
                    preview.extend(shlex.join(step) for step in steps)
                jobs.append((key, steps))
            if len(json.dumps(preview)) > 32000:
                raise ValueError("Select fewer tools.")
            token = uuid.uuid4().hex
            self.pending = (token, time.monotonic()+90, found, jobs)
            return {"approval": token, "preview": preview}
        if (request.keys() != {"op", "approval"} or request["op"] != "apply" or
                not pending or request["approval"] != pending[0] or time.monotonic() >= pending[1]
                or found != pending[2] or any(k not in available for k, _ in pending[3])):
            raise ValueError("Review a fresh plan. The selection expired, changed or was already used.")
        jobs = pending[3]
        for number, (key, steps) in enumerate(jobs, 1):
            def update(step, phase="Running"):
                if report:
                    report(dict(key=key, number=number, total=len(jobs), step=step,
                                steps=max(1, len(steps)), phase=phase))

            self.history.insert(0, {"key":key, "time":int(time.time()), "result":"Started"})
            del self.history[25:]
            save_history(self.history)
            try:
                if key == "configure/freehand":
                    update(1)
                    import runpy
                    helper = Path(__file__).resolve().with_name(
                        "desqlo-freehand" if Path(__file__).name == "desqlo-tools" else "freehand_task.py")
                    runpy.run_path(str(helper))["save_profile"](found["freehand"], self.project)
                    self.configured = True
                    result = "Profile saved"
                else:
                    install(key, steps, update)
                    result = ("Verify in client" if key.startswith("token/") else
                              "Detected" if location(key) else "Check PATH")
                update(max(1, len(steps)), result)
                self.history[0]["result"] = result
                save_history(self.history)
            except (OSError, ValueError) as exc:
                self.history[0]["result"] = "Failed"
                save_history(self.history)
                raise ValueError(f"{key} failed. Check this host before retrying. Earlier changes may remain.") from exc
        return {"tools":self.catalog()[1], "history":self.history, "complete":True}


def web_session():
    def report(progress):
        print(json.dumps({"progress":progress}), flush=True)

    session = WebSession()
    for line in sys.stdin:
        try:
            response = session.handle(json.loads(line), report if os.getenv("DESQLO_SETUP_PROGRESS") == "1" else None)
        except (ValueError, OSError) as exc:
            response = {"error": str(exc)[:512], "history":session.history}
        print(json.dumps(response), flush=True)
