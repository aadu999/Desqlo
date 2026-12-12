#!/usr/bin/env python3
"""Run one reviewed task in a separately isolated FreeHand VM. No gateway access needed."""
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
    parser.add_argument("--freehand", type=Path, required=True, help="Absolute FreeHand executable")
    args = parser.parse_args()
    if not args.freehand.is_absolute():
        parser.error("Use an absolute path")
    with args.bundle.open("rb") as file:
        raw = file.read(65537)
    if len(raw) > 65536:
        parser.error("Oversized task")
    item = json.loads(raw)
    task_id = str(UUID(item["id"]))
    text = prompt(item)
    print("Review this untrusted request in a disposable VM. FreeHand has full shell access here.",
          json.dumps(item, indent=2, ensure_ascii=True), sep="\n", file=sys.stderr)
    print("Type the full task ID to start FreeHand:", file=sys.stderr, flush=True)
    if not sys.stdin.isatty() or sys.stdin.readline().strip() != task_id:
        sys.exit("Cancelled")
    # Only the local operator selects the executable and working directory.
    return subprocess.run([str(args.freehand), "-p", text], stdin=subprocess.DEVNULL).returncode


if __name__ == "__main__":
    sys.exit(main())
