import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import pilot_scorecard as pilot


def observation(workflow="usual", case="bench_private", **more):
    return dict({"operator": "op_private", "case": case, "workflow": workflow, "seconds": 60,
                 "correct": True, "false_recovery": False, "setup_seconds": 15, "support_seconds": 4}, **more)


class ScorecardTest(unittest.TestCase):
    def test_only_same_case_and_operator_enter_pairs(self):
        rows = [observation(), observation("manual", seconds=42),
                observation(case="b", correct=False, false_recovery=True),
                observation("manual", "b", seconds=50),
                observation(case="c"), observation("manual", "c", correct=False, seconds=9),
                observation(case="d", seconds=888), observation("manual", "d", operator="other", seconds=1)]
        report = pilot.scorecard(json.dumps(rows))
        self.assertIn("8 observations", report)
        self.assertIn("Overall  correct 6/8, false confirmations 1/8", report)
        self.assertIn("3 pairs, usual only 1, manual only 1", report)
        self.assertIn("Paired usual  correct 2/3, false confirmations 1/3", report)
        self.assertIn("Paired manual  correct 2/3, false confirmations 0/3, decision (s) 42, correct decision (s) 46", report)
        self.assertIn("Better 1, worse 1, unchanged 1", report)
        self.assertIn("Seconds saved when both correct (1 pairs) 18", report)

    def test_missing_measurements_are_not_zero(self):
        report = pilot.scorecard(json.dumps([observation("review", cost_cents=0, latency_ms=500),
                                             observation("review", "other", cost_cents=20),
                                             observation("review", "third"), observation("challenge", correct=False)]))
        self.assertIn("0 pairs, usual only 0, review only 3", report)
        self.assertNotIn("Paired", report)
        self.assertIn("Reported cost (cents) 10.0, missing 1/3", report)
        self.assertIn("Latency (ms) 500, missing 2/3", report)
        self.assertIn("Reported cost (cents) n/a, missing 1/1", report)
        self.assertIn("correct decision (s) n/a", report)

    def test_invalid_or_duplicate_data_rejected(self):
        bad = [[], {}, [None], [observation(), observation()], [observation("manual", cost_cents=1)],
               [observation("challenge", latency_ms=True)], [observation("review", cost_cents=-1)],
               [observation(unknown="private")], [observation(workflow=[])], [observation("other")],
               [observation(seconds=True)], [observation(correct=1)], [observation(operator="a@b")],
               [observation(case="")], [observation(support_seconds=1.0)], [observation(false_recovery=None)]]
        for key in observation():
            row = observation()
            del row[key]
            bad.append([row])
        for rows in bad:
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                pilot.scorecard(json.dumps(rows))
        with self.assertRaisesRegex(ValueError, "Duplicate"):
            pilot.scorecard(json.dumps([observation()]).replace("{", '{"seconds":0,'))

    def test_cli_does_not_echo_identifiers_or_paths(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "filename_private.json"
            for data, valid in ((None, False), ("private{", False), (json.dumps([observation()]), True),
                                (json.dumps([observation(extra_private="secret_private")]), False)):
                if data is not None:
                    path.write_text(data)
                process = subprocess.run([sys.executable, pilot.__file__, path],
                                         capture_output=True, text=True, timeout=10)
                self.assertEqual(process.returncode == 0, valid)
                self.assertNotIn("private", process.stdout + process.stderr)
                if not valid:
                    self.assertFalse(process.stdout)


if __name__ == "__main__":
    unittest.main()
