"""No provider calls or package downloads. Test with disposable tool launchers."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
from uuid import uuid4

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import freehand_task as fh
import tool_setup as tools


class ToolSetup(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        self.bin = self.home / "test tools"
        self.bin.mkdir()
        env = patch.dict(os.environ, HOME=tmp.name, PATH=str(self.bin), DESQLO_SECRET="test")
        env.start()
        self.addCleanup(env.stop)

    def fake(self, name, body="exit 0"):
        path = self.bin/name
        path.write_text("#!/bin/sh\n" + body + "\n")
        path.chmod(0o700)
        return path

    def test_scan_and_plans(self):
        project = self.home/"repo"
        project.mkdir()
        (project/"pyproject.toml").touch()
        for key in [*tools.CLIENTS, "git", "python3", "uv", "npm"]:
            self.fake(key, "exit 1")
        with patch("subprocess.run") as run:
            found, needed = tools.inventory(project)
            self.assertTrue({"git", "uv", "ruff"} <= needed)
            self.assertEqual(tools.plan("freehand", found)[0][-1], "freehand-ai")
            self.assertEqual(tools.plan("typescript", found)[0][-1], "typescript@latest")
            for client in tools.CLIENTS:
                steps = tools.plan("token/"+client, found)
                self.assertEqual(steps[1][-1], tools.TOKEN_REV)
                self.assertIn(tools.TOKEN_REPO+".git", steps[0])
                self.assertNotIn(str(project), str(steps))
            for invalid in ["token/unknown", "codex", "untrusted"]:
                with self.assertRaises(ValueError):
                    tools.plan(invalid, found)
            run.assert_not_called()

    @patch("os.geteuid", return_value=1000)
    def test_reviewed_install_and_failure(self, _):
        self.fake("uv", 'test -z "$DESQLO_SECRET" || exit 1\nprintf "%s\\n" "$@" > "$HOME/args"')
        steps = tools.plan("freehand", tools.inventory()[0])
        tools.install("freehand", steps)
        self.assertEqual((self.home/"args").read_text().splitlines(), steps[0][1:])
        self.fake("uv", "exit 2")
        with self.assertRaisesRegex(ValueError, "Step 1"):
            tools.install("freehand", steps)

    @patch("os.geteuid", return_value=1000)
    def test_plugin_checkout_and_client_commands(self, _):
        self.fake("git", 'if [ "$1" = clone ]; then /bin/mkdir "$4"; fi')
        self.fake("python3")
        self.fake("codex", 'echo "$*" >> "$HOME/plugin-log"')
        steps = tools.plan("token/codex", tools.inventory()[0])
        tools.install("token/codex", steps)
        self.assertTrue(tools.recorded("codex"))
        lines = (self.home/"plugin-log").read_text().splitlines()
        self.assertEqual(lines, ["plugin marketplace add " + steps[0][-1],
                                 "plugin add tokeneconomizer@tokeneconomizer"])

    def test_saved_freehand_profile_and_review(self):
        exe = self.fake("freehand")
        with self.assertRaises(ValueError):
            fh.save_profile("freehand", self.home)
        fh.save_profile(exe, self.home)
        self.assertEqual(fh.profile_path().stat().st_mode & 0o777, 0o600)
        task = {"id": str(uuid4()), "status": "running", "title": "Review",
                "instructions": "Check tests", "workspace": "/untrusted"}
        bundle = self.home/"task.json"
        bundle.write_text(json.dumps(task))
        with (patch.object(sys, "argv", ["worker", "--configured", str(bundle)]),
              patch.object(sys, "stdin") as tty, patch("subprocess.run") as run):
            tty.isatty.return_value = True
            tty.readline.return_value = "no"
            with self.assertRaises(SystemExit):
                fh.main()
            run.assert_not_called()
            tty.readline.return_value = task["id"]
            fh.main()
            run.assert_called_once_with([str(exe), "-p", fh.prompt(task)],
                                        stdin=subprocess.DEVNULL, cwd=self.home)
        fh.profile_path().chmod(0o644)
        with self.assertRaises(ValueError):
            fh.read_profile()
