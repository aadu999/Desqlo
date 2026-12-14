from pathlib import Path
import sqlite3
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import quickstart as setup


class QuickstartTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)
        self.db = self.folder / "gateway.db"

    def test_init_and_restart(self):
        def fake_server(argv, **kwargs):
            self.assertNotIn("synthetic-password", str(argv))
            self.assertEqual(kwargs["input"], b"synthetic-password\n")
            with sqlite3.connect(argv[2]) as conn:
                conn.execute("CREATE TABLE fixture(id INTEGER)")
        with patch.object(setup.getpass, "getpass", return_value="synthetic-password") as prompt, \
                patch.object(setup.subprocess, "run", side_effect=fake_server) as init:
            for _ in range(2):
                self.assertEqual(setup.initialize("server", self.folder), self.db)
            self.assertEqual(prompt.call_count, 2)
            init.assert_called_once()
            self.assertEqual(self.db.stat().st_mode & 0o777, 0o600)

    def test_no_reset_or_symlink_following(self):
        self.db.symlink_to(self.folder / "unrelated")
        with self.assertRaises(SystemExit):
            setup.initialize("server", self.folder)
        self.assertFalse(self.db.exists())

    def test_password_mismatch_leaves_no_database(self):
        with patch.object(setup.getpass, "getpass", side_effect=["synthetic-password","different"]):
            with self.assertRaises(SystemExit):
                setup.initialize("server", self.folder)
        self.assertFalse(self.db.exists())

    def test_stop_requests_are_scoped_to_one_launch(self):
        with patch.object(Path, "home", return_value=self.folder):
            self.assertEqual(setup.local_state("agent"), "Stopped")
            owner = setup.LocalProcess("agent", paired=True)
            self.addCleanup(owner.close)
            with self.assertRaises(BlockingIOError):
                setup.LocalProcess("agent")
            self.assertEqual(setup.local_state("agent", stop_if="Running"), "Paired")
            self.assertFalse(owner.requested())
            self.assertEqual(setup.local_state("agent", stop_if="Paired"), "Stopping")
            self.assertTrue(owner.requested())
            owner.close()
            self.assertEqual(setup.local_state("agent"), "Stopped")
            replacement = setup.LocalProcess("agent")
            self.addCleanup(replacement.close)
            self.assertFalse(replacement.requested())
            self.assertEqual(setup.local_state("server"), "Stopped")

    def test_control_link_is_rejected(self):
        with patch.object(Path, "home", return_value=self.folder):
            folder = self.folder / ".local/share/desqlo/quickstart"
            folder.mkdir(mode=0o700, parents=True)
            (folder / "server.control").symlink_to(self.db)
            with self.assertRaises(OSError):
                setup.LocalProcess("server")
            self.assertFalse(self.db.exists())
