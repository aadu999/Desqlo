"""Exercise the release's offline install and migration code in a fresh HOME."""
import os
from pathlib import Path
import subprocess
import shutil
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]


class AgentOnly(unittest.TestCase):
    def test_upgrade(self):
        with tempfile.TemporaryDirectory() as temp:
            home = Path(temp)
            src = home / "bin"
            src.mkdir()
            for name in ("desqlo-server", "desqlo-agent", "desqlo-desktop", "desqlo-virtual-desktop", "aether-mcp"):
                (src / name).write_text("fixture")
            for name in ("desqlo.png", "desqlo-server.png"):
                (home / name).touch()
            script = shutil.copy(ROOT / "packaging/native/install.sh", home)
            def run(mode):
                return subprocess.run(["sh", script, mode], check=True, env=dict(os.environ, HOME=temp),
                                      stdout=subprocess.DEVNULL)
            # The first PC needs the host engine but only one launcher.
            for mode in ("6", "5"):
                run(mode)
                self.assertTrue((home / ".local/bin/desqlo-agent").exists())
                self.assertFalse((home / ".local/bin/desqlo-agent-setup").exists())
                self.assertEqual([p.name for p in (home / ".local/share/applications").iterdir()],
                                 ["one.desqlo.Server.desktop"])
            with tempfile.TemporaryDirectory() as fresh:
                subprocess.run(["sh", script, "2"], check=True, env=dict(os.environ, HOME=fresh),
                               stdout=subprocess.DEVNULL)
                for name in ("desqlo-server", "desqlo-server-setup", "aether-mcp"):
                    self.assertFalse((Path(fresh) / ".local/bin" / name).exists())
                self.assertEqual([p.name for p in (Path(fresh) / ".local/share/applications").iterdir()],
                                 ["one.desqlo.Agent.desktop"])
            run("2")
            installed = home / ".local/bin"
            self.assertTrue((installed / "desqlo-agent-setup").is_file())
            self.assertTrue((installed / "desqlo-server-setup").exists())
            menu = home / ".local/share/applications"
            self.assertTrue((menu / "one.desqlo.Agent.desktop").exists())
            run("1")
            (menu / "one.desqlo.Console.desktop").touch()
            pin = home / ".local/share/desqlo/operator/browser.json"
            pin.parent.mkdir()
            pin.write_text("fixture")
            run("5")
            self.assertEqual(pin.read_text(), "fixture")
            self.assertEqual(sorted(p.name for p in menu.iterdir()),
                             ["one.desqlo.Agent.desktop", "one.desqlo.Server.desktop"])
            (src / "desqlo-desktop").unlink()
            with self.assertRaises(subprocess.CalledProcessError):
                run("5")
            self.assertEqual((installed / "desqlo-agent-setup").read_text(), "fixture")
