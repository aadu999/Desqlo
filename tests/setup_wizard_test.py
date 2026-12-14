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

    def test_mfa_pairing_is_device_bound_private_and_single_use(self):
        import base64
        import hashlib
        import json
        import tempfile
        from unittest.mock import patch
        seed = b"12345678901234567890"
        record = {key:base64.b64encode(bytes([i])*32).decode() for i,key in enumerate(("device","operator"))}
        fingerprint = hashlib.sha256(bytes(32)).digest().hex(":")
        self.assertEqual(wizard.checked_browser(json.dumps(record), fingerprint),record)
        payload = bytes([1]) + bytes(32) + bytes([1])*32
        check = hashlib.sha256(payload).digest()[:8]
        code = base64.urlsafe_b64encode(payload + check).decode().rstrip("=")
        self.assertEqual(wizard.checked_browser(code, fingerprint), record)
        self.assertEqual(wizard.comparison_code(record), check.hex(" ", 2))
        for bad in (code[:-1], code + "=", code[:60] + "!" + code[61:], "B" + code[1:], code[:-2] + "AA"):
            with self.assertRaises(ValueError):
                wizard.checked_browser(bad, fingerprint)
        with self.assertRaises(ValueError):
            wizard.checked_browser(json.dumps(record),"different")
        with self.assertRaises(ValueError):
            wizard.checked_browser(json.dumps(dict(record,totp="injected")),fingerprint)
        with tempfile.TemporaryDirectory() as home, patch.object(wizard.time, "time", return_value=59):
            path = Path(home)/"private/browser.json"
            with self.assertRaises(ValueError):
                wizard.save_browser(path,record,seed,"123456")
            self.assertFalse(path.exists())
            wizard.save_browser(path,record,seed,"287082")
            self.assertEqual(path.stat().st_mode & 0o777,0o600)
            self.assertEqual(int.from_bytes(Path(str(path)+".attempts").read_bytes()[:8],"big"),1)
            with self.assertRaises(ValueError):
                wizard.save_browser(path,record,seed,"287082")
