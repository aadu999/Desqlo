"""Exercise the shipped shell functions with no network or live state."""
from pathlib import Path
import subprocess
import unittest

script = (Path(__file__).resolve().parents[1] / "site/install.sh").read_text()
source = script.split("bootstrap </dev/tty")[0]


class ReleaseInstall(unittest.TestCase):
    def test_retry(self):
        code = source + """
state=/nonexistent
secret(){ IFS= read -r value; }
password
[ "$first" = valid-fixture-pass ] && [ "$second" = "$first" ]
"""
        output = subprocess.check_output(["sh", "-c", code], text=True,
            input="short\nvalid-fixture-pass\nwrong\nvalid-fixture-pass\nvalid-fixture-pass\n")
        self.assertIn("Too short", output)
        self.assertIn("Passwords differ", output)
        self.assertNotIn("fixture", output)

    def test_integrity(self):
        code = source + """
tmp=$(mktemp -d)
trap cleanup EXIT
os=Linux
curl(){ printf invalid >"$tmp/test"; }
sha256sum(){ echo wrong; }
fetch test https://example.invalid expected
"""
        self.assertNotEqual(subprocess.call(["sh", "-c", code]), 0)
        self.assertNotIn("python", script)
        self.assertNotIn("cargo build", script)
