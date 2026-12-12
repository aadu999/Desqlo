#!/usr/bin/env python3
"""Run only the fixed entrypoint of a local, operator-pinned offline check image."""
import argparse
import http.client
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import time
from uuid import UUID, uuid4

from delegate import request


def docker(*args):
    return subprocess.run(["docker", *args], stdin=subprocess.DEVNULL, capture_output=True,
                          text=True, timeout=10, check=True).stdout.strip()


def verify(image):
    if not re.fullmatch(r"sha256:[a-f0-9]{64}", image):
        raise ValueError("Pin a full local image ID")
    info = json.loads(docker("image", "inspect", image))[0]
    if info["Id"] != image or info["Config"].get("Volumes"):
        raise ValueError("Image mismatch or declared volumes")


def run(image, timeout, alive):
    name = "desqlo-check-" + uuid4().hex
    # No task text, command overrides, output, secrets, volumes or host paths cross this boundary.
    try:
        docker("run", "--detach", "--name", name, "--pull=never", "--network=none",
               "--read-only", "--user=65534:65534", "--cap-drop=ALL",
               "--security-opt=no-new-privileges:true", "--pids-limit=64", "--cpus=1",
               "--memory=512m", "--memory-swap=512m", "--log-driver=none", "--no-healthcheck",
               "--tmpfs=/tmp:rw,noexec,nosuid,nodev,size=64m", image)
        deadline = time.monotonic() + timeout
        while True:
            if time.monotonic() >= deadline:
                return "failed", "Worker time limit exceeded"
            state = json.loads(docker("inspect", "--format", "{{json .State}}", name))
            if state["Status"] == "exited":
                code = int(state["ExitCode"])
                return ("completed" if code == 0 else "failed"), f"Offline check exited with status {code}"
            if state["Status"] != "running":
                return "failed", "Unexpected container state"
            if not alive():
                return None
            time.sleep(2)
    finally:
        docker("rm", "--force", "--volumes", name)


def cycle(call, image, timeout):
    def inbox():
        call("/heartbeat", {"image": image})
        return call("", None)["tasks"]

    tasks = inbox()
    if any(t["status"] == "running" for t in tasks):
        return
    task = next((t for t in tasks if t.get("image") == image and t["status"] == "queued"), None)
    if not task:
        return
    key = str(UUID(task["id"]))
    path = "/" + key
    revision = int(task["revision"])
    claim = call(path, {"revision": revision, "status": "running", "image": image})
    if claim["id"] != key or claim["status"] != "running" or claim["revision"] != revision + 1:
        raise ValueError("Invalid claim")

    def alive():
        return any(t["id"] == key and t["status"] == "running" and t["revision"] == revision + 1
                   and t.get("image") == image for t in inbox())

    if not alive():
        return
    try:
        result = run(image, timeout, alive)
    except subprocess.SubprocessError:
        call(path, {"revision": revision + 1, "image": image, "status": "failed",
                    "result": "Container runtime error. Inspect worker before restarting."})
        raise
    if result:
        status, summary = result
        call(path, {"revision": revision + 1, "image": image, "status": status, "result": summary})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", required=True)
    parser.add_argument("--token-file", required=True, type=Path)
    parser.add_argument("--image", required=True)
    parser.add_argument("--timeout", type=int, default=300)
    parser.add_argument("--once", action="store_true")
    args = parser.parse_args()
    if not 1 <= args.timeout <= 3600:
        parser.error("Timeout must be between 1 and 3600 seconds")
    with args.token_file.open() as source:
        if os.fstat(source.fileno()).st_mode & 0o077:
            parser.error("Delegate credential must be owner-only")
        token = source.read(128).strip()

    def stop(*_):
        raise SystemExit(0)

    signal.signal(signal.SIGTERM, stop)
    while True:
        verify(args.image)
        cycle(lambda path, body: request(args.server, token, path, body, timeout=4),
              args.image, args.timeout)
        if args.once:
            return
        time.sleep(10)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError, http.client.HTTPException):
        sys.exit("Worker stopped. Check the runtime, inbox, credential and any leftover check container.")
