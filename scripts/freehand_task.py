#!/usr/bin/env python3
"""Run one reviewed task in a separately isolated agent VM. No gateway access needed."""
import argparse
import json
import os
import shlex
import shutil
import tempfile
from pathlib import Path
import subprocess
import sys
from uuid import UUID


def profile_path():
    return Path.home() / ".config" / "desqlo-freehand" / "profile.json"


def validate(executable, workspace):
    exe, root = Path(executable), Path(workspace)
    if not str(exe).isprintable() or not str(root).isprintable():
        raise ValueError("Choose paths without control characters.")
    if not exe.is_absolute() or not exe.is_file() or not os.access(exe, os.X_OK):
        raise ValueError("Choose an executable FreeHand file using an absolute path.")
    if not root.is_absolute() or not root.is_dir() or not os.access(root, os.R_OK | os.X_OK):
        raise ValueError("Choose an accessible project folder using an absolute path.")
    # Preserve the launcher name for symlinked multicall executables.
    return exe, root.resolve(strict=True)


def private(path):
    info = path.lstat()
    if path.is_symlink() or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise ValueError(f"Expected a private, non-symlink path owned by you at {path}")


def save_profile(executable, workspace):
    exe, root = validate(executable, workspace)
    path = profile_path()
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    private(path.parent)
    with tempfile.NamedTemporaryFile(dir=path.parent, mode="w", delete=False) as tmp:
        try:
            json.dump({"executable": str(exe), "workspace": str(root)}, tmp)
            tmp.flush()
            os.fsync(tmp.fileno())
            os.replace(tmp.name, path)
        finally:
            Path(tmp.name).unlink(missing_ok=True)


def read_profile():
    path = profile_path()
    private(path.parent)
    private(path)
    if not path.is_file() or path.stat().st_size > 16384:
        raise ValueError("Invalid FreeHand profile.")
    data = json.loads(path.read_bytes())
    if not isinstance(data, dict) or not all(isinstance(data.get(k), str) for k in ("executable", "workspace")):
        raise ValueError("Invalid FreeHand profile.")
    return data["executable"], data["workspace"]


def prompt(item):
    if item.get("status") != "running" or not all(
        isinstance(item.get(k), str) and item[k].strip() for k in ("title", "instructions")
    ):
        raise ValueError("Expected a claimed task")
    return "Task: " + item["title"] + "\n\n" + item["instructions"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path, nargs="?")
    targets = parser.add_mutually_exclusive_group(required=True)
    targets.add_argument("--setup", action="store_true", help="Configure FreeHand locally")
    targets.add_argument("--configured", action="store_true", help="Use saved FreeHand settings")
    for tool in ("freehand", "codex", "opencode"):
        targets.add_argument("--" + tool, type=Path, help="Absolute local executable")
    targets.add_argument("--antigravity-export", type=Path, help="New JSON handoff file for manual IDE review")
    args = parser.parse_args()
    if args.setup:
        if args.bundle:
            parser.error("Setup does not accept tasks")
        parser.error("Open Desqlo Agent → FreeHand")
        return 0
    if not args.bundle:
        parser.error("Select a claimed task bundle")
    options = {}
    if args.configured:
        try:
            args.freehand, workspace = validate(*read_profile())
        except (ValueError, OSError) as exc:
            parser.error(f"Check FreeHand settings with --setup. {exc}")
        print("Project folder", ascii(str(workspace)), file=sys.stderr)
        options["cwd"] = workspace
    target = args.freehand or args.codex or args.opencode or args.antigravity_export
    if not target.is_absolute():
        parser.error("Use an absolute path")
    with args.bundle.open("rb") as file:
        raw = file.read(65537)
    if len(raw) > 65536:
        parser.error("Oversized task")
    item = json.loads(raw)
    task_id = str(UUID(item["id"]))
    text = prompt(item)
    print("Review this untrusted request in a disposable VM. Agents may execute commands.",
          json.dumps(item, indent=2, ensure_ascii=True), sep="\n", file=sys.stderr)
    print("Local target", ascii(str(target)), file=sys.stderr)
    print("Type the full task ID to continue:", file=sys.stderr, flush=True)
    if not sys.stdin.isatty() or sys.stdin.readline().strip() != task_id:
        sys.exit("Cancelled")
    # Only the local operator selects the executable and working directory.
    if args.antigravity_export:
        with os.fdopen(os.open(target, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "w") as output:
            json.dump({"id": task_id, "untrusted_request": text}, output, indent=2)
        return 0
    if args.codex:
        return subprocess.run([str(target), "exec", "--sandbox", "read-only", "-"],
                              input=text.encode("utf-8")).returncode
    flags = ["run", "--agent", "plan"] if args.opencode else ["-p"]
    return subprocess.run([str(target), *flags, text], stdin=subprocess.DEVNULL, **options).returncode


if __name__ == "__main__":
    sys.exit(main())
