import subprocess
import unittest
from pathlib import Path


class CloudflareTest(unittest.TestCase):
    def test_control_stays_in_native_server(self):
        path = Path(__file__).resolve().parents[1] / "site/cloudflare-test.sh"
        subprocess.run(["sh", "-n", path], check=True)
        self.assertIn("--quick", path.read_text())
        for unsafe in ("TUNNEL_TOKEN", "DESQLO_OPERATOR", "cloudflared tunnel", "python"):
            self.assertNotIn(unsafe, path.read_text())
