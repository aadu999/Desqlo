import contextlib
import io
from pathlib import Path
import subprocess
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from adoption import snapshot


class AdoptionTest(unittest.TestCase):
    def test_denied_is_unknown_and_daily_rows_are_omitted(self):
        def fake(path):
            if path == "/traffic/views":
                raise subprocess.CalledProcessError(1, "gh")
            if path == "/traffic/clones":
                return {"count": 3, "uniques": 2, "clones": ["daily"]}
            return {"stargazers_count": 0, "forks_count": 1, "license": None}

        with contextlib.redirect_stderr(io.StringIO()):
            result = snapshot(fake)
        self.assertIsNone(result["views_14d"])
        self.assertEqual(result["clones_14d"], {"count": 3, "uniques": 2})
        self.assertEqual(result["stars"], 0)
