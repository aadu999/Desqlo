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
