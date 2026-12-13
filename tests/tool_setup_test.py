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
                                        stdin=subprocess.DEVNULL, cwd=self.home.resolve())
        fh.profile_path().chmod(0o644)
        with self.assertRaises(ValueError):
            fh.read_profile()

    def test_web_session_rejects_unknown_and_unapproved_actions(self):
        self.fake("uv")
        os.environ["DESQLO_TOOL_ALLOW"] = "ruff"
        session = tools.WebSession()
        for keys in ([], ["ruff", "ruff"], ["freehand"], ["../ruff"], [None]):
            with self.assertRaises(ValueError):
                session.handle({"op":"plan", "keys":keys})
        with self.assertRaises(ValueError):
            session.handle({"op":"plan", "keys":["ruff"], "args":["extra"]})
        steps = session.handle({"op":"plan", "keys":["ruff"]})
        with self.assertRaises(ValueError):
            session.handle({"op":"apply", "approval":steps["approval"], "keys":["freehand"]})
        with self.assertRaises(ValueError):
            session.handle({"op":"apply", "approval":steps["approval"]})

    @patch("tool_setup.install")
    def test_web_plan_consumed_expired_and_separate(self, install):
        self.fake("uv")
        os.environ["DESQLO_TOOL_ALLOW"] = "ruff"
        session = tools.WebSession()
        def request():
            plan = session.handle({"op":"plan", "keys":["ruff"]})
            return {"op":"apply", "approval":plan["approval"]}
        approval = request()
        with self.assertRaises(ValueError):
            tools.WebSession().handle(approval)
        with patch("time.monotonic", return_value=float("inf")), self.assertRaises(ValueError):
            session.handle(approval)
        approval = request()
        session.handle({"op":"scan"})
        with self.assertRaises(ValueError):
            session.handle(approval)
        approval = request()
        self.fake("ruff")
        with self.assertRaises(ValueError):
            session.handle(approval)
        (self.bin/"ruff").unlink()
        install.assert_not_called()
        approval = request()
        self.assertTrue(session.handle(approval)["complete"])
        with self.assertRaises(ValueError):
            session.handle(approval)
        install.assert_called_once()

    def test_web_profile_uses_host_paths(self):
        tool = self.fake("freehand")
        os.environ.update(DESQLO_TOOL_ALLOW="configure/freehand", DESQLO_AGENT_WORKSPACE=str(self.home))
        session = tools.WebSession()
        plan = session.handle({"op":"plan", "keys":["configure/freehand"]})
        self.assertFalse(fh.profile_path().exists())
        session.handle({"op":"apply", "approval":plan["approval"]})
        self.assertEqual(fh.read_profile(), (str(tool), str(self.home.resolve())))
        recent = tools.WebSession().handle({"op":"scan"})["history"]
        self.assertEqual(recent[0]["result"], "Profile saved")
        self.assertNotIn(str(tool), str(recent))
