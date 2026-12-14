"""Offline tests for the Python embedded in the public single-command installer."""
import io
import tarfile
import tempfile
import unittest
from pathlib import Path

script = (Path(__file__).resolve().parents[1] / "site/install.sh").read_text()
source = script.split("<<'PYTHON'\n")[1].split("\nPYTHON\n")[0]
api = {"__name__": "fixture"}
exec(compile(source, "installer", "exec"), api)
target = api["target"]


class ReleaseInstall(unittest.TestCase):
    def test_pinned_prompt_update(self):
        current = (Path(__file__).resolve().parents[1] / "scripts/quickstart.py").read_text()
        original = current[:current.index('        message = "Password: "')] + r'''        password = prompt("Password: ")
        if len(password) < 12 or any(c in password for c in "\r\n\0"):
            raise SystemExit("Use at least 12 characters on one line.")
        if password != prompt("Confirm password: "):
            raise SystemExit("Passwords did not match.")
''' + current[current.index("    # Publish only"):]
        with tempfile.TemporaryDirectory() as temp:
            helper = Path(temp) / "quickstart.py"
            helper.write_text(original)
            api["update_prompt"](helper)
            self.assertEqual(helper.read_text(), current)
            with self.assertRaises(ValueError):
                api["update_prompt"](helper)

    def test_resume_only_complete_matching_apps(self):
        with tempfile.TemporaryDirectory() as temp:
            base = Path(temp)
            apps = base / "Applications"
            resume = api["resume_mac"]
            self.assertFalse(resume(apps, base))
            (apps / "Desqlo Command Center.app").mkdir(parents=True)
            with self.assertRaises(ValueError):
                resume(apps, base)
            for role in ("Agent", "Server"):
                folder = apps / f"Desqlo {role}.app/Contents/Resources/bin"
                folder.mkdir(parents=True)
                for name in ("desqlo-server", "desqlo-agent"):
                    (base / name).write_text(name)
                    (folder / name).write_text(name)
            self.assertTrue(resume(apps, base))
            (folder / name).write_text("different")
            with self.assertRaises(ValueError):
                resume(apps, base)
            (folder / name).unlink()
            (folder / name).symlink_to(base / name)
            with self.assertRaises(ValueError):
                resume(apps, base)

    def test_platforms(self):
        for machine, suffix in [("arm64", "aarch64"), ("x86_64", "x86_64")]:
            self.assertEqual(target("Darwin", machine, None, (), True, False), "macos-" + suffix)
        for cpu, distro, version, desktop, suffix in [
            ("x86_64", "ubuntu", (22, 4), True, "ubuntu-22.04"),
            ("x86_64", "ubuntu", (24, 4), True, "ubuntu-24.04"),
            ("aarch64", "ubuntu", (24, 4), True, "ubuntu-24.04-arm"),
            ("x86_64", "debian", (12,), False, "ubuntu-22.04"),
            ("aarch64", "debian", (12,), False, "rpi-arm64"),
            ("armv7l", "raspbian", (12,), False, "rpi-armv7"),
        ]:
            self.assertTrue(target("Linux", cpu, distro, version, desktop, False).endswith(suffix))
        for cpu, distro, version in [("x86_64", "ubuntu", (22, 4)), ("aarch64", "debian", (12,)),
                                      ("x86_64", "ubuntu", (20, 4)), ("i386", "ubuntu", (24, 4))]:
            with self.assertRaises(ValueError):
                target("Linux", cpu, distro, version, True, True)

    def test_extract(self):
        with tempfile.TemporaryDirectory() as temp:
            base = Path(temp)
            archive = base / "test.tar.gz"
            with tarfile.open(archive, "w:gz") as out:
                for name in ["bin/desqlo-server", "bin/desqlo-agent", "../escape"]:
                    member = tarfile.TarInfo("test/" + name)
                    member.size = 1
                    out.addfile(member, io.BytesIO(b"x"))
            with self.assertRaises(ValueError):
                api["extract"](archive, base, "test", True, False)
            self.assertFalse((base / "test/bin/desqlo-server").exists())
            self.assertTrue((base / "test/bin/desqlo-agent").exists())
            self.assertFalse((base / "escape").exists())

    def test_panel_options_and_enrollment_handoff(self):
        from unittest.mock import patch
        with patch("builtins.input", return_value=""):
            self.assertEqual(api["panel_options"](), ["--local"])
        with patch("builtins.input", return_value="2"):
            self.assertEqual(api["panel_options"](), ["--quick"])
        uuid = "de11aaaa-5555-4444-aaaa-bbbbbbbbbbbb"
        with tempfile.TemporaryDirectory() as temp, patch.object(Path, "home", return_value=Path(temp)):
            base = Path(temp)
            cred = base / ".cloudflared" / (uuid + ".json")
            cred.parent.mkdir()
            cred.write_text("{}")
            cred.chmod(0o600)
            with patch("builtins.input", side_effect=["3", "Desk.example.org", uuid]):
                self.assertEqual(api["panel_options"](), ["--named", "desk.example.org", uuid])
            for host in ("https://example.org", "desk.trycloudflare.com", "desk.example.org\n  bad"):
                with patch("builtins.input", side_effect=["3", host, uuid]), self.assertRaises(ValueError):
                    api["panel_options"]()
            helper = base / "setup.py"
            helper.write_bytes((Path(__file__).resolve().parents[1] / "scripts/ubuntu_setup.py").read_bytes())
            api["handoff"](helper)
            code = helper.read_text()
            compile(code, helper, "exec")
            self.assertIn("Enrollment changed", code)
            self.assertNotIn("host = launch(", code)
            with self.assertRaises(ValueError):
                api["handoff"](helper)

    def test_linux_panel_upgrade_keeps_gateway(self):
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as temp, patch.object(Path, "home", return_value=Path(temp)):
            base = Path(temp)
            binary = base / ".local/bin/desqlo-server"
            binary.parent.mkdir(parents=True)
            binary.write_text("gateway")
            setup = binary.with_name("desqlo-server-setup")
            setup.write_text("old")
            panel = base / "panel"
            panel.write_text("new")
            self.assertEqual(api["install_panel"](panel, False), [setup])
            self.assertEqual(setup.read_text(), "new")
            self.assertEqual(setup.stat().st_mode & 0o777, 0o700)
            self.assertEqual(binary.read_text(), "gateway")
