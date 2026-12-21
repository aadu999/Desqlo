#!/usr/bin/env python3
"""Rehearse a failed bench and its rerun with two disposable local observers."""
import argparse
from contextlib import ExitStack, closing
import json
import os
from pathlib import Path
import secrets
import signal
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
COMMANDS = ("crosscheck", "stale", "mismatch", "matched")


def environment(home, label):
    return dict(HOME=str(home), TMPDIR=str(home), PATH=str(home / "empty"),
                DESQLO_HOST_PROFILE="observer", DESQLO_DISCOVER_AGENTS="0",
                DESQLO_TEST_REPORT=str(home / (label + ".json")))


def run(home, env, args, data=b""):
    return subprocess.run(args, cwd=home, env=env, input=data, capture_output=True,
                          check=True, timeout=30).stdout


def stop(child):
    if child.poll() is None:
        child.terminate()
        try:
            child.wait(timeout=5)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()


def publish(home, label, run_info, finished):
    xml = home / "report.xml"
    xml.write_text("<testsuite>" + "<testcase/>" * run_info["passed"] +
                   "<testcase><failure/></testcase>" * run_info["failed"] + "</testsuite>")
    os.utime(xml, (finished, finished))
    run(home, environment(home, label), [sys.executable, "-I", ROOT / "scripts/report_tests.py",
                                         run_info["suite"], xml, "--revision", run_info["revision"]])
    return dict(run_info, finished_at=finished)


def drill(binaries, smoke):
    fixture = json.loads((ROOT / "tests/fixtures/incident.json").read_text())
    failed = fixture["baseline"]["run"]
    reference = fixture["comparison"]["run"]
    passed = dict(reference, revision=failed["revision"])
    with tempfile.TemporaryDirectory(prefix="desqlo-drill-") as tmp, ExitStack() as stack:
        home = Path(tmp)
        env = environment(home, "gateway")
        db = home / "gateway.db"
        server = [binaries / "desqlo-server", "--db", db]
        password = secrets.token_hex(24)
        children = []

        def start(args, child_env):
            child = subprocess.Popen(args, cwd=home, env=child_env, stdin=subprocess.DEVNULL,
                                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            stack.callback(stop, child)
            children.append(child)

        def wait_for(check):
            deadline = time.monotonic() + 45
            while time.monotonic() < deadline:
                if any(c.poll() is not None for c in children):
                    raise RuntimeError("One of the disposable processes stopped.")
                if check():
                    return
                time.sleep(.2)
            raise RuntimeError("Timed out waiting for the local drill.")

        run(home, env, server + ["init-admin"], (password + "\n").encode())
        tokens = {label: run(home, env, server + ["add-device", "--pair", label])
                  for label in ("Pi A", "Pi B")}
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        address = f"127.0.0.1:{port}"
        url = f"http://localhost:{port}"
        start(server + ["serve", "--listen", address, "--rp-origin", url, "--rp-id", "localhost"], env)

        def ready():
            with socket.socket() as probe:
                probe.settimeout(1)
                return probe.connect_ex(("127.0.0.1", port)) == 0

        wait_for(ready)
        failure_time = int(time.time()) - 150
        expected = {}
        for label, row, timestamp in (("Pi A", failed, failure_time), ("Pi B", reference, failure_time - 20)):
            agent = [binaries / "desqlo-agent", "--config", home / (label + ".config")]
            settings = environment(home, label)
            run(home, settings, agent + ["enroll", "--server", "http://" + address, "--token-stdin"],
                tokens.pop(label))
            expected[label] = publish(home, label, row, timestamp)
            start(agent + ["run", "--headless"], settings)

        conn = stack.enter_context(closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)))

        def received():
            rows = conn.execute("SELECT label,summary FROM devices JOIN test_reports ON id=device_id")
            return {label: runs[0] for label, summary in rows if (runs := json.loads(summary))} == expected

        wait_for(received)
        wait_for(lambda: conn.execute(
            "SELECT 1 FROM fleet_incidents JOIN devices ON id=device_id WHERE label='Pi A' "
            "AND cleared IS NULL AND json_extract(alert,'$.failed')='E'").fetchone())
        print("Two synthetic observers ready. Pi A failed E on X. Pi B passed E on Y.", flush=True)
        if not smoke and sys.stdin.isatty() and sys.stdout.isatty():
            print(f"Open {url} in a private window. Disposable password {password}")
            print("Open Track recovery. Try crosscheck, then record your action on Pi A.")
            print("Try stale, mismatch and matched in order. Refresh evidence after each.")
            print("Use Check latest run on the dashboard. Enter quit to discard this drill.", flush=True)
        commands = COMMANDS if smoke else (line.rstrip("\r\n") for line in sys.stdin)
        for command in commands:
            if command == "quit":
                break
            if command not in COMMANDS:
                print("Choose crosscheck, stale, mismatch, matched or quit.", flush=True)
                continue
            label = "Pi B" if command == "crosscheck" else "Pi A"
            if command == "stale":
                timestamp = failure_time + 1
                if timestamp <= expected[label]["finished_at"]:
                    print("Use stale before fresh Pi A passes. Restart to repeat.", flush=True)
                    continue
            else:
                # A rerun must finish strictly after an action in the current second.
                now = int(time.time())
                wait_for(lambda: int(time.time()) > now)
                timestamp = int(time.time())
            row = reference if command == "mismatch" else passed
            expected[label] = publish(home, label, row, timestamp)
            wait_for(received)
            print(f"{command} received on {label}. Refresh evidence.", flush=True)
    print("Drill stopped. Disposable state removed.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", required=True, type=Path)
    parser.add_argument("--smoke", action="store_true", help="verify the disposable stack without sign-in")
    args = parser.parse_args()
    if not args.smoke and not (sys.stdin.isatty() and sys.stdout.isatty()):
        parser.error("Use a private terminal or --smoke for noninteractive verification.")

    def interrupt(*_):
        raise KeyboardInterrupt

    signal.signal(signal.SIGTERM, interrupt)
    signal.signal(signal.SIGHUP, interrupt)
    try:
        drill(args.bin_dir.resolve(), args.smoke)
    except KeyboardInterrupt:
        return 130
    except (OSError, sqlite3.Error, subprocess.SubprocessError, RuntimeError):
        print("Drill failed. Check local binaries, clock and loopback availability.", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
