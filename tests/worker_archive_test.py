"""Exercise real archive staging with disposable binaries and no signing keys."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]


class WorkerArchiveTest(unittest.TestCase):
    def test_optional_workers(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            shutil.copytree(ROOT / "packaging", root / "packaging")
            for name in ("README.md", "scripts/model_worker.py", "scripts/delegate.py",
                         "scripts/virtual-desktop.sh"):
                (root / name).parent.mkdir(exist_ok=True)
                shutil.copyfile(ROOT / name, root / name)

            def stub(name, body="exit 0"):
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("#!/bin/sh\n" + body + "\n")
                path.chmod(0o755)

            for binary in ("desqlo-agent", "desqlo-agent-headless", "desqlo-server", "aether-mcp"):
                stub("target/release/" + binary)
            stub("target/native/aarch64-apple-darwin")
            stub("native/server-panel/build.sh", 'touch "target/native/$(uname -m)-unknown-linux-gnu"')
            stub("tools/iconutil", 'touch "$5"')
            stub("tools/codesign")
            stub("tools/strip")
            if sys.platform == "darwin":
                # BSD tar lacks the release runner's GNU reproducibility flags.
                stub("tools/tar", '[ "$1" = -C ] || exec /usr/bin/tar "$@"; exec /usr/bin/tar -C "$2" -cf - .')
                stub("tools/sha256sum", 'exec shasum -a 256 "$@"')
            env = dict(PATH=str(root / "tools") + os.pathsep + os.environ["PATH"],
                       HOME=tmp, VERSION="fixture", SOURCE_DATE_EPOCH="1700000000")
            for label, command in (
                ("mac", ["packaging/native/bundle.sh", "target/release", "macos-aarch64-apple-darwin", "dist"]),
                ("desktop", ["packaging/linux/make-dist.sh", "--label", "desktop"]),
                ("headless", ["packaging/linux/make-dist.sh", "--label", "headless", "--headless-only"]),
            ):
                with self.subTest(label=label):
                    subprocess.run(["sh", *command], cwd=root, env=env, check=True, stdout=subprocess.PIPE)
                    dest = root / label
                    dest.mkdir()
                    archive, = root.rglob("*.tar.gz")
                    with tarfile.open(archive) as tar:
                        for name in ("model_worker.py", "delegate.py", "README.md"):
                            entry = tar.getmember("./scripts/" + name)
                            self.assertTrue(entry.isfile())
                            (dest / name).write_bytes(tar.extractfile(entry).read())
                    archive.unlink()
                    result = subprocess.run([sys.executable, "-B", "model_worker.py", "--help"],
                                            cwd=dest, env=env, check=True, stdout=subprocess.PIPE)
                    self.assertIn(b"--incident-json-schema", result.stdout)
