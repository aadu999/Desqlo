#!/usr/bin/env python3
"""Run one reviewed task in a separately isolated agent VM. No gateway access needed."""
import argparse
import json
from pathlib import Path
import subprocess
import sys
from uuid import UUID


def prompt(item):
    if item.get("status") != "running" or not all(
        isinstance(item.get(k), str) and item[k].strip() for k in ("title", "instructions")
    ):
        raise ValueError("Expected a claimed task")
    return "Task: " + item["title"] + "\n\n" + item["instructions"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    targets = parser.add_mutually_exclusive_group(required=True)
    for tool in ("freehand", "codex", "opencode"):
        targets.add_argument("--" + tool, type=Path, help="Absolute local executable")
    targets.add_argument("--antigravity-export", type=Path, help="New JSON handoff file for manual IDE review")
    args = parser.parse_args()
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
        import os
        with os.fdopen(os.open(target, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "w") as output:
            json.dump({"id": task_id, "untrusted_request": text}, output, indent=2)
        return 0
    if args.codex:
        return subprocess.run([str(target), "exec", "--sandbox", "read-only", "-"],
                              input=text.encode("utf-8")).returncode
    flags = ["run", "--agent", "plan"] if args.opencode else ["-p"]
    return subprocess.run([str(target), *flags, text], stdin=subprocess.DEVNULL).returncode


if __name__ == "__main__":
    sys.exit(main())
