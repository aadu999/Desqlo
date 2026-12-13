import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

if sys.platform.startswith("linux"):
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
    import workspaces as ws


@unittest.skipUnless(sys.platform.startswith("linux"), "Linux desktop sessions")
class WorkspaceTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        env = patch.dict(os.environ, HOME=temp.name, PATH=".:/usr/bin::relative",
                         DISPLAY=":7", SSH_AUTH_SOCK="private", DESQLO_OPERATOR_UNTIL="forever")
        env.start()
        self.addCleanup(env.stop)
        self.path = ws.identity("lab").parent.parent

    def test_private_homes(self):
        self.assertEqual(ws.names(), [])
        for name in ("lab", "design"):
            ws.identity(name).touch(mode=0o600)
        self.assertEqual(ws.names(), ["design", "lab"])
        env = ws.environment(self.path, "/bin/agent")
        self.assertEqual(env["PATH"], "/usr/bin")
        self.assertFalse({"DISPLAY", "SSH_AUTH_SOCK", "DESQLO_OPERATOR_UNTIL"} & env.keys())
        self.assertEqual(env["DESQLO_HOST_PROFILE"], "observer")
        projects = Path(env["HOME"]) / "Projects"
        self.assertEqual(projects.stat().st_mode & 0o777, 0o700)
        (projects / "marker").touch()
        other = ws.environment(ws.folder("design"), "/bin/agent")
        self.assertFalse((Path(other["HOME"]) / "Projects/marker").exists())

    def test_limits(self):
        for name in ("", "../outside", "/tmp", "A", "x" * 33):
            with self.assertRaises(ValueError):
                ws.identity(name)
        for size, tool in (("0x0", ""), ("1280x720", "unknown")):
            with self.assertRaises(ValueError):
                ws.start("lab", "unused", size, tool)
        (ws.base() / "alias").symlink_to(self.path)
        with self.assertRaises(SystemExit):
            ws.identity("alias")

    def test_stop_only_current_session(self):
        state = self.path / "session.json"
        session = dict(id="a"*24, state="Running", size="1280x720", tool="")
        state.write_text(json.dumps(session))
        self.assertIsNone(ws.status("lab"))
        with self.assertRaises(ValueError):
            ws.stop("lab")
        fd = ws.lock(self.path)
        self.addCleanup(os.close, fd)
        with self.assertRaises(BlockingIOError):
            ws.lock(self.path)
        ws.stop("lab")
        ws.stop("lab")
        self.assertTrue((self.path / ("stop-" + session["id"])).is_file())
        state.write_text(json.dumps(dict(session, id="../invalid")))
        with self.assertRaises(ValueError):
            ws.stop("lab")
