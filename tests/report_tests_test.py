import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


class ReportTest(unittest.TestCase):
    def test_counts_bounded_and_invalid_inputs_leave_history_intact(self):
        with tempfile.TemporaryDirectory() as folder:
            target = Path(folder) / "history.json"
            xml = Path(folder) / "test.xml"

            def publish(text):
                xml.write_text(text)
                return subprocess.run(
                    [sys.executable, str(Path(__file__).resolve().parents[1] / "scripts/report_tests.py"),
                     "api", str(xml), "--revision", "a" * 40],
                    env={**os.environ, "DESQLO_TEST_REPORT": str(target)}, capture_output=True
                ).returncode

            target.write_text(json.dumps([{"finished_at": 1}] * 20))
            self.assertEqual(publish('<testsuites><testsuite tests="3"><testcase/>'
                                     '<testcase><error>private</error><failure/></testcase>'
                                     '<testcase><skipped/></testcase></testsuite></testsuites>'), 0)
            original = target.read_text()
            self.assertNotIn("private", original)
            rows = json.loads(original)
            self.assertEqual(len(rows), 20)
            self.assertEqual([rows[0][k] for k in ("passed", "failed", "skipped")], [1, 1, 1])
            self.assertEqual(target.stat().st_mode & 0o777, 0o600)
            for bad in ['<!DOCTYPE a><testsuite/>', '<testsuite tests="2"><testcase/></testsuite>',
                        '<testsuite failures="1"><testcase/></testsuite>', '<malformed>']:
                self.assertNotEqual(publish(bad), 0)
                self.assertEqual(target.read_text(), original)


if __name__ == "__main__":
    unittest.main()
