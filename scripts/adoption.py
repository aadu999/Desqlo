#!/usr/bin/env python3
"""Print one aggregate GitHub snapshot for Desqlo. No client telemetry."""
from datetime import datetime, timezone
import json
import subprocess
import sys


def github(path):
    result = subprocess.run(["gh", "api", "--hostname", "github.com",
                             "repos/aadu999/Desqlo" + path],
                            capture_output=True, timeout=30, check=True)
    return json.loads(result.stdout)


def snapshot(fetch=github):
    repo = fetch("")
    data = {"utc": datetime.now(timezone.utc).isoformat(),
            "stars": repo["stargazers_count"], "forks": repo["forks_count"],
            "license_detected": (repo.get("license") or {}).get("spdx_id")}
    for metric in ("views", "clones"):
        try:
            report = fetch("/traffic/" + metric)
            data[metric + "_14d"] = {key: report[key] for key in ("count", "uniques")}
        except (subprocess.SubprocessError, ValueError, KeyError):
            data[metric + "_14d"] = None
            print(f"{metric} unavailable. Check GitHub traffic permissions and connectivity.", file=sys.stderr)
    return data


if __name__ == "__main__":
    try:
        print(json.dumps(snapshot(), sort_keys=True))
    except (OSError, subprocess.SubprocessError, ValueError, KeyError):
        sys.exit("Cannot read repository metadata. Check gh installation, authentication and network.")
