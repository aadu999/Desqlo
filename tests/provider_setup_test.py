"""Private local provider configuration with synthetic credentials only."""
from pathlib import Path
import os
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import setup_wizard as wizard


class Providers(unittest.TestCase):
    def test_private_files_and_model_update(self):
        with tempfile.TemporaryDirectory() as folder, patch.dict(os.environ, HOME=folder):
            for name in wizard.AI_PROVIDERS:
                with self.assertRaises(ValueError):
                    wizard.save_provider(name, "fixture-1", "")
                wizard.save_provider(name, "fixture-1", "synthetic")
                wizard.save_provider(name, "fixture-2", "")
                model, key = wizard.provider_files(name)
                self.assertEqual(key.read_text(), "synthetic")
                self.assertEqual(model.read_text(), "fixture-2")
                for path in (model, key, model.parent):
                    self.assertEqual(path.stat().st_mode & 0o077, 0)
            with self.assertRaises(ValueError):
                wizard.save_provider("../bad", "model", "synthetic")
            with self.assertRaises(ValueError):
                wizard.save_provider("Gemini", "model", "a\nb")
