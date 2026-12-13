from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import setup_wizard as wizard


class WizardTest(unittest.TestCase):
    def test_gateway_origin(self):
        for site in ["https://lab.example.org", "http://localhost:8090", "http://[::1]:9090"]:
            self.assertEqual(wizard.origin(site + "/"), site)
        for bad in ["http://lab.example.org", "https://user@site", "https://site/#token",
                    "https://site?token=x", "https://site/path", "https://site:65536",
                    "file:///etc", "https://bad host", "http://localhost.evil"]:
            with self.assertRaises(ValueError):
                wizard.origin(bad)

    def test_pairing_accepts_only_token_data(self):
        token = "DESQLO_ENROLL_" + "1" * 48
        self.assertTrue(wizard.TOKEN.fullmatch(token))
        for bad in [token + " ", token[:-1], "https://other.example/" + token, token + "\nrun"]:
            with self.assertRaises(ValueError):
                wizard.qr_matrix(bad)
