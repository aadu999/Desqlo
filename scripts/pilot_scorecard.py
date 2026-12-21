#!/usr/bin/env python3
"""Summarize consented pilot observations locally. See docs/bench-drill-contract.md."""
import argparse
import json
from pathlib import Path
import re
from statistics import median
import sys


WORKFLOWS = ("usual", "manual", "review", "challenge")
MODEL = {"review", "challenge"}
TIMES = {"seconds", "setup_seconds", "support_seconds"}
OPTIONAL = {"cost_cents", "latency_ms"}
REQUIRED = TIMES | {"operator", "case", "workflow", "correct", "false_recovery"}


class InvalidObservation(ValueError):
    """Safe validation message with no ledger contents."""


def unique_fields(pairs):
    fields = dict(pairs)
    if len(fields) != len(pairs):
        raise InvalidObservation("Duplicate JSON field.")
    return fields


def observations(data):
    rows = json.loads(data, object_pairs_hook=unique_fields)
    if not isinstance(rows, list) or not rows:
        raise InvalidObservation("Expected a nonempty JSON array.")
    groups = {name: {} for name in WORKFLOWS}
    for number, row in enumerate(rows, 1):
        if not isinstance(row, dict) or not REQUIRED <= row.keys() <= REQUIRED | OPTIONAL:
            raise InvalidObservation(f"Row {number} has missing or unknown fields.")
        for field in ("operator", "case"):
            if not isinstance(row[field], str) or not re.fullmatch("[A-Za-z0-9_-]{1,32}", row[field]):
                raise InvalidObservation(f"Row {number} needs a short {field} alias.")
        workflow = row["workflow"]
        if workflow not in WORKFLOWS or (workflow not in MODEL and OPTIONAL & row.keys()):
            raise InvalidObservation(f"Row {number} has invalid workflow or model fields.")
        for field in ("correct", "false_recovery"):
            if type(row[field]) is not bool:
                raise InvalidObservation(f"Row {number} needs a boolean for {field}.")
        for field in TIMES | (OPTIONAL & row.keys()):
            if type(row[field]) is not int or row[field] < 0:
                raise InvalidObservation(f"Row {number} needs a nonnegative integer for {field}.")
        key = row["operator"], row["case"]
        if key in groups[workflow]:
            raise InvalidObservation(f"Row {number} repeats an operator, case and workflow.")
        groups[workflow][key] = row
    return groups


def midpoint(values):
    return median(values) if values else "n/a"


def outcomes(rows):
    n = len(rows)
    correct = [r["seconds"] for r in rows if r["correct"]]
    false = sum(r["false_recovery"] for r in rows)
    return (f"correct {len(correct)}/{n}, false confirmations {false}/{n}, "
            f"decision (s) {midpoint([r['seconds'] for r in rows])}, "
            f"correct decision (s) {midpoint(correct)}")


def scorecard(data):
    groups = observations(data)
    all_rows = [row for group in groups.values() for row in group.values()]
    lines = [f"{len(all_rows)} observations. Times and costs are medians. n/a means no observations.",
             f"Overall  {outcomes(all_rows)}",
             f"Setup {median(r['setup_seconds'] for r in all_rows)}s, "
             f"support {median(r['support_seconds'] for r in all_rows)}s"]
    usual = groups["usual"]
    for name, group in groups.items():
        if not group:
            continue
        rows = group.values()
        lines.append(f"\n{name}  {outcomes(rows)}")
        if name in MODEL:
            for field, label in (("cost_cents", "Reported cost (cents)"), ("latency_ms", "Latency (ms)")):
                values = [r[field] for r in rows if field in r]
                lines.append(f"  {label} {midpoint(values)}, missing {len(group)-len(values)}/{len(group)}")
        if name == "usual":
            continue
        keys = usual.keys() & group.keys()
        lines.append(f"  {len(keys)} pairs, usual only {len(usual)-len(keys)}, {name} only {len(group)-len(keys)}")
        if not keys:
            continue
        for label, cohort in (("usual", usual), (name, group)):
            lines.append(f"  Paired {label}  {outcomes([cohort[k] for k in keys])}")
        changes = [group[k]["correct"] - usual[k]["correct"] for k in keys]
        both = [usual[k]["seconds"] - group[k]["seconds"] for k in keys
                if usual[k]["correct"] and group[k]["correct"]]
        lines.append(f"  Better {changes.count(1)}, worse {changes.count(-1)}, unchanged {changes.count(0)}")
        lines.append(f"  Seconds saved when both correct ({len(both)} pairs) {midpoint(both)}")
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("file", type=Path)
    args = parser.parse_args()
    try:
        report = scorecard(args.file.read_text(encoding="utf-8"))
    except InvalidObservation as exc:
        sys.exit(str(exc))
    except (OSError, ValueError, RecursionError, OverflowError):
        sys.exit("Could not read pilot data. Check the local UTF-8 JSON file.")
    print(report)


if __name__ == "__main__":
    main()
