#!/usr/bin/env python3
"""Publish counts from one completed JUnit file to a private local agent snapshot."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import re
import tempfile
import time
from xml.parsers import expat


def counts(path):
    result = dict(passed=0, failed=0, skipped=0)
    case = None
    stack = []

    def start(name, attrs):
        nonlocal case
        if not stack and name not in ("testsuite", "testsuites"):
            raise ValueError("expected JUnit testsuite or testsuites")
        if name in ("testsuite", "testsuites") and stack and stack[-1][0] not in ("testsuite", "testsuites"):
            raise ValueError("invalid suite nesting")
        if len(stack) >= 64:
            raise ValueError("JUnit nesting exceeds 64")
        if name == "testcase":
            if not stack or stack[-1][0] != "testsuite" or case is not None:
                raise ValueError("nested testcase")
            case = "passed"
        elif name in ("failure", "error") and not case:
            raise ValueError("suite-level error without a testcase")
        elif case and name in ("failure", "error"):
            case = "failed"
        elif case == "passed" and name == "skipped":
            case = "skipped"
        stack.append((name, attrs, result.copy()))

    def end(name):
        nonlocal case
        _, attrs, before = stack.pop()
        if name in ("testsuite", "testsuites"):
            total = sum(result.values()) - sum(before.values())
            failures = int(attrs.get("failures", 0)) + int(attrs.get("errors", 0))
            if (int(attrs.get("tests", total)) != total
                    or failures > result["failed"] - before["failed"]
                    or int(attrs.get("skipped", 0)) > result["skipped"] - before["skipped"]):
                raise ValueError("incomplete JUnit testcase data")
        if name == "testcase":
            result[case] += 1
            case = None

    def reject(*_):
        raise ValueError("DTD forbidden")

    parser = expat.ParserCreate()
    parser.StartDoctypeDeclHandler = reject
    parser.StartElementHandler = start
    parser.EndElementHandler = end
    with path.open("rb") as source:
        for _ in range(512):
            chunk = source.read(65536)
            if not chunk:
                break
            parser.Parse(chunk)
        if source.read(1):
            raise ValueError("JUnit file exceeds 32 MiB")
        parser.Parse(b"", True)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("suite")
    parser.add_argument("junit", type=Path)
    parser.add_argument("--revision", help="full lowercase commit SHA of tested code")
    args = parser.parse_args()
    if not re.fullmatch(r"[a-zA-Z0-9_.-]{1,48}", args.suite):
        parser.error("invalid suite")
    if args.revision and not re.fullmatch(r"[a-f0-9]{40}(?:[a-f0-9]{24})?", args.revision):
        parser.error("invalid revision")
    target = Path(os.environ["DESQLO_TEST_REPORT"])
    finished = int(args.junit.stat().st_mtime)
    if not 0 < finished <= time.time() + 300:
        parser.error("check report timestamp")
    row = dict(suite=args.suite, revision=args.revision, finished_at=finished, **counts(args.junit))
    target.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    with target.with_name(target.name + ".lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        history = []
        if target.exists():
            with target.open("rb") as previous:
                history = json.loads(previous.read(8193))
        history.insert(0, row)
        history.sort(key=lambda item: item["finished_at"], reverse=True)
        with tempfile.NamedTemporaryFile(mode="w", dir=target.parent, delete=False) as tmp:
            json.dump(history[:20], tmp, separators=(",", ":"))
        os.replace(tmp.name, target)


if __name__ == "__main__":
    main()
