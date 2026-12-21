import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import bench_drill as drill


class BenchDrill(unittest.TestCase):
    def test_observer_environment_is_allowlisted(self):
        with patch.dict(os.environ, DESQLO_HOST_PROFILE="trusted-operator",
                        DESQLO_MODEL_POLICY="fixture", DESQLO_DISCOVER_AGENTS="1",
                        HTTPS_PROXY="fixture", API_KEY="fixture"):
            env = drill.environment(Path("/synthetic"), "Pi A")
            self.assertEqual(env["DESQLO_HOST_PROFILE"], "observer")
            self.assertEqual(env["DESQLO_DISCOVER_AGENTS"], "0")
            self.assertEqual(env["DESQLO_TEST_REPORT"], "/synthetic/Pi A.json")
            self.assertFalse({"DESQLO_MODEL_POLICY", "API_KEY", "HTTPS_PROXY"} & env.keys())

    def test_fixed_publisher_writes_separate_reports(self):
        fixture = json.loads((drill.ROOT / "tests/fixtures/incident.json").read_text())
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory)
            for bench, case in (("Pi A", "baseline"), ("Pi B", "comparison")):
                row = drill.publish(home, bench, fixture[case]["run"], 1700000000)
                self.assertEqual(row["finished_at"], 1700000000)
            for bench, failed in (("Pi A", 1), ("Pi B", 0)):
                rows = json.loads((home / (bench + ".json")).read_text())
                self.assertEqual([r["failed"] for r in rows], [failed])

    @patch("bench_drill.subprocess.Popen")
    @patch("bench_drill.run", return_value=b"private")
    @patch("bench_drill.socket.socket")
    def test_interrupt_after_start_reaps_child_and_removes_home(self, socket, run, popen):
        socket.return_value.__enter__.return_value.getsockname.return_value = ("127.0.0.1", 3456)
        socket.return_value.__enter__.return_value.connect_ex.side_effect = KeyboardInterrupt
        popen.return_value.poll.return_value = None
        with self.assertRaises(KeyboardInterrupt):
            drill.drill(Path("/synthetic"), True)
        popen.return_value.terminate.assert_called_once()
        popen.return_value.wait.assert_called_once()
        self.assertFalse(popen.call_args.kwargs["cwd"].exists())

    def test_redirected_interactive_mode_never_starts_or_prints_credentials(self):
        result = subprocess.run([sys.executable, drill.__file__, "--bin-dir", "/synthetic"],
                                input=b"quit\n", capture_output=True)
        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stdout, b"")
        self.assertIn(b"private terminal", result.stderr)

    def test_bad_binary_path_fails_closed_without_disclosing_credentials(self):
        with tempfile.TemporaryDirectory() as directory:
            result = subprocess.run([sys.executable, drill.__file__, "--bin-dir", directory, "--smoke"],
                                    capture_output=True, env={"TMPDIR": directory})
            self.assertEqual(result.returncode, 1)
            self.assertEqual(result.stdout, b"")
            self.assertNotIn(b"password", result.stderr)
            self.assertEqual(list(Path(directory).iterdir()), [])
