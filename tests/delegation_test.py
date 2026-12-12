"""Exercise the local handoff with a stand-in for the external model harness."""
from contextlib import redirect_stderr
from io import StringIO
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
from uuid import uuid4

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import delegate
import freehand_task


class DelegationTest(unittest.TestCase):
    def test_no_remote_plaintext_or_redirect(self):
        for origin in ("http://example.org", "https://name:pass@example.org", "https://example.org/path"):
            with self.assertRaises(ValueError):
                delegate.request(origin, "a" * 64)
        with patch("http.client.HTTPSConnection") as conn:
            conn.return_value.getresponse.return_value.status = 302
            with self.assertRaises(ValueError):
                delegate.request("https://example.org", "a" * 64)
            conn.return_value.request.assert_called_once()

    def test_freehand_requires_claim_review_and_one_prompt_argument(self):
        task = {"id": str(uuid4()), "status": "queued", "title": "Review",
                "instructions": "Line one\n'quoted text' and $value"}
        with self.assertRaises(ValueError):
            freehand_task.prompt(task)
        task["status"] = "running"
        with tempfile.TemporaryDirectory() as folder:
            bundle = Path(folder) / "task.json"
            bundle.write_text(json.dumps(task))
            argv = ["worker", str(bundle), "--freehand", "/opt/freehand"]
            with (patch.object(sys, "argv", argv), redirect_stderr(StringIO()),
                  patch("subprocess.run") as run, patch.object(sys, "stdin") as tty):
                tty.isatty.return_value = False
                with self.assertRaises(SystemExit):
                    freehand_task.main()
                tty.isatty.return_value = True
                tty.readline.return_value = "wrong"
                with self.assertRaises(SystemExit):
                    freehand_task.main()
                run.assert_not_called()
                tty.readline.return_value = task["id"]
                freehand_task.main()
                run.assert_called_once_with(["/opt/freehand", "-p", freehand_task.prompt(task)],
                                            stdin=subprocess.DEVNULL)


    def test_local_target_overrides_bundle_and_exports_exclusively(self):
        task = {"id": str(uuid4()), "status": "running", "title": "Plan",
                "instructions": "Summarize", "executable": "/ignored", "extra": "private"}
        with tempfile.TemporaryDirectory() as folder:
            bundle = Path(folder) / "task.json"
            bundle.write_text(json.dumps(task))
            out = Path(folder) / "handoff.json"
            argv = ["worker", str(bundle), "--codex", "/opt/codex"]
            with (patch.object(sys, "argv", argv), redirect_stderr(StringIO()),
                  patch("subprocess.run") as run, patch.object(sys, "stdin") as tty):
                tty.isatty.return_value = True
                tty.readline.return_value = task["id"]
                freehand_task.main()
                text = freehand_task.prompt(task)
                run.assert_called_once_with(["/opt/codex", "exec", "--sandbox", "read-only", "-"],
                                            input=text.encode())
                argv[2:] = ["--opencode", "/opt/opencode"]
                freehand_task.main()
                run.assert_called_with(["/opt/opencode", "run", "--agent", "plan", text],
                                       stdin=subprocess.DEVNULL)
                argv[2:] = ["--antigravity-export", str(out)]
                self.assertEqual(freehand_task.main(), 0)
                self.assertEqual(json.loads(out.read_text()), {"id": task["id"], "untrusted_request": text})
                with self.assertRaises(FileExistsError):
                    freehand_task.main()
                self.assertEqual(run.call_count, 2)


if __name__ == "__main__":
    unittest.main()
