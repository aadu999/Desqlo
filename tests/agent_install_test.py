"""Verify the agent-only path never installs a gateway or resets another installation."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]


class AgentOnly(unittest.TestCase):
    def test_linux(self):
        with tempfile.TemporaryDirectory() as temp:
            home = Path(temp)
            src = home / "bin"
            src.mkdir()
            for name in ("desqlo-server", "desqlo-agent", "aether-mcp"):
                (src / name).write_text("#!/bin/sh\nexit 0\n")
            env = dict(os.environ, HOME=temp, XDG_DATA_HOME=str(home / "share"))
            subprocess.run(["sh", ROOT / "packaging/linux/install-desktop.sh", "--bin-dir", src,
                            "--agent-only"], check=True, env=env, stdout=subprocess.DEVNULL)
            installed = home / ".local/bin"
            self.assertTrue((installed / "desqlo-agent-setup").is_file())
            self.assertTrue((installed / "desqlo-agent").is_file())
            for name in ("desqlo-server", "desqlo-server-setup", "aether-mcp"):
                self.assertFalse((installed / name).exists())
            self.assertEqual([p.name for p in (home / "share/applications").iterdir()],
                             ["one.desqlo.Agent.desktop"])

    @unittest.skipUnless(sys.platform == "darwin", "macOS app builder")
    def test_mac(self):
        try:
            import tkinter
        except ImportError:
            self.skipTest("Tk required")
        with tempfile.TemporaryDirectory() as temp:
            home = Path(temp)
            agent = home / "desqlo-agent"
            agent.write_text("#!/bin/sh\nexit 0\n")
            agent.chmod(0o700)
            apps = home / "Applications"
            subprocess.run([sys.executable, ROOT / "scripts/install_macos.py", "--bin-dir", home,
                            "--destination", apps, "--agent-only"], check=True)
            self.assertEqual([p.name for p in apps.iterdir()], ["Desqlo Agent.app"])
            app = apps / "Desqlo Agent.app"
            subprocess.run(["codesign", "--verify", "--strict", app], check=True)
            self.assertFalse((app / "Contents/MacOS/Desqlo").read_bytes().startswith(b"#!"))
            self.assertIn("setup_wizard.py", (app / "Contents/Resources/start-wizard.sh").read_text())
            binaries = apps / "Desqlo Agent.app/Contents/Resources/bin"
            self.assertEqual([p.name for p in binaries.iterdir()], ["desqlo-agent"])
