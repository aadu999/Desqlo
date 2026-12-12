#!/usr/bin/env python3
"""Interact with one Desqlo inbox from a trusted controller. No shell execution."""
import argparse
import http.client
import json
import os
from pathlib import Path
import re
import sys
from urllib.parse import urlsplit
from uuid import UUID


def request(origin, token, path="", data=None, *, timeout=15):
    parsed = urlsplit(origin)
    if (parsed.path not in ("", "/") or not parsed.hostname or parsed.username is not None
            or parsed.query or parsed.fragment or "\\" in origin):
        raise ValueError("Use the HTTPS gateway origin")
    if parsed.scheme == "https":
        transport = http.client.HTTPSConnection
    elif parsed.scheme == "http" and parsed.hostname in ("127.0.0.1", "::1"):
        transport = http.client.HTTPConnection
    else:
        raise ValueError("HTTPS required outside loopback")
    if not re.fullmatch("[a-f0-9]{64}", token):
        raise ValueError("Invalid delegate token")
    client = transport(parsed.hostname, parsed.port, timeout=timeout)
    try:
        client.request("GET" if data is None else "POST", "/api/delegate" + path,
                       body=None if data is None else json.dumps(data),
                       headers={"Authorization": "Bearer " + token, "Content-Type": "application/json"})
        response = client.getresponse()
        if response.status != 200:
            raise ValueError(f"Gateway returned {response.status}. Refresh your inbox before retrying.")
        raw = response.read(2_000_001)
        if len(raw) > 2_000_000:
            raise ValueError("Oversized response")
        return json.loads(raw)
    finally:
        client.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", required=True)
    parser.add_argument("--token-file", type=Path, required=True)
    commands = parser.add_subparsers(dest="action", required=True)
    commands.add_parser("list")
    for action in ("claim", "progress", "completed", "failed"):
        cmd = commands.add_parser(action)
        cmd.add_argument("task", type=UUID)
        cmd.add_argument("revision", type=int)
    args = parser.parse_args()
    with args.token_file.open() as source:
        if os.fstat(source.fileno()).st_mode & 0o077:
            parser.error("Restrict the token file to its owner (chmod 600)")
        token = source.read(128).strip()
    if args.action == "list":
        result = request(args.server, token)
    else:
        data = {"revision": args.revision}
        if args.action == "claim":
            data["status"] = "running"
        else:
            limit = 500 if args.action == "progress" else 4000
            data.update(status=args.action, result=sys.stdin.read(limit+1).strip())
            if not 0 < len(data["result"].encode()) <= limit:
                parser.error(f"Supply a reviewed summary of up to {limit} bytes on stdin")
        result = request(args.server, token, "/" + str(args.task), data)
    print(json.dumps(result, indent=2, ensure_ascii=True))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, http.client.HTTPException) as exc:
        sys.exit(str(exc))
