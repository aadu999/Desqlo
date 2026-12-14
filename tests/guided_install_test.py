"""Exercise interactive choices without installing packages or launching an actual host."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]


class GuidedTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name)
        self.scripts = self.home / "scripts"
        self.scripts.mkdir()
        self.bin = self.home / ".local/bin"
        self.bin.mkdir(parents=True)
        self.guided = self.scripts / "guided_install.sh"
        shutil.copyfile(ROOT / "scripts/guided_install.sh", self.guided)
        self.stub("id", "echo 1000")
        self.stub("uname", 'echo "$PLATFORM"')
        self.stub("open", "echo opened")
        self.stub("desqlo-agent-setup", "echo opened")
        self.stub("cargo", "exit 1")
        self.stub("python3", 'if [ "$1" != -c ]; then shift; printf "[%s]\\n" "$@"; fi')
        (self.scripts / "ubuntu_install.sh").write_text('printf "[%s]\\n" "$@"')

    def stub(self, name, body):
        path = self.bin / name
        path.write_text("#!/bin/sh\n" + body + "\n")
        path.chmod(0o700)

    def launch(self, platform, answer):
        env = dict(os.environ, HOME=str(self.home), PLATFORM=platform, PATH=f"{self.bin}:/usr/bin:/bin")
        return subprocess.run(["sh", self.guided, "--from-source"], input=answer, text=True, env=env, capture_output=True)

    def test_choices(self):
        for platform in ("Linux", "Darwin"):
            with self.subTest(platform=platform):
                for choice in ("", "3"):
                    result = self.launch(platform, choice + "\n--headless my PC\n")
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertIn("[--label=--headless my PC]", result.stdout)
                    self.assertEqual("[--headless]" in result.stdout, choice == "3")
                    self.assertEqual("[--install]" in result.stdout, platform == "Darwin")
                result = self.launch(platform, "2\n")
                self.assertIn("[--install-only]", result.stdout)
                self.assertIn("opened", result.stdout)
                self.assertNotEqual(self.launch(platform, "other\n").returncode, 0)
