"""Offline checks for the temporary gateway helper."""
import contextlib
import os
from pathlib import Path
import runpy
import sys
import tempfile
import unittest
from unittest.mock import patch

api = runpy.run_path(str(Path(__file__).resolve().parents[1] / "site/cloudflare-test.py"))


class CloudflareTest(unittest.TestCase):
    def test_no_inherited_grant_or_tunnel_credentials(self):
        home = Path("/fixture")
        with patch.dict(os.environ, {"DESQLO_HOST_PROFILE": "trusted-operator",
                                     "DESQLO_OPERATOR_UNTIL": "9999999999",
                                     "DESQLO_TOOL_ALLOW": "ruff", "TUNNEL_TOKEN": "fixture"}, clear=True):
            for role in ("gateway", "tunnel", "observer", "paired-mfa"):
                env = api["environment"](role, home, home)
                self.assertNotIn("TUNNEL_TOKEN", env)
                self.assertNotIn("DESQLO_OPERATOR_UNTIL", env)
                self.assertEqual("DESQLO_TOOL_ALLOW" in env, role == "paired-mfa")
                self.assertEqual("DESQLO_OPERATOR_KEY_FILE" in env, role == "paired-mfa")
                self.assertEqual("DESQLO_REQUIRE_STEPUP" in env, role == "gateway")
                self.assertEqual(env.get("DESQLO_HOST_PROFILE"), role if role in ("observer", "paired-mfa") else None)
            with self.assertRaises(ValueError):
                api["environment"]("trusted-operator", home, home)

    def test_shutdown_and_exact_origin(self):
        with contextlib.ExitStack() as stack:
            child, origin = api["launch"](stack, [sys.executable, "-c",
                'import time; print("https://bad.trycloudflare.com.example https://ok.trycloudflare.com |", flush=True); time.sleep(20)'],
                {}, api["ORIGIN"])
            self.assertEqual(origin, "https://ok.trycloudflare.com")
        self.assertIsNotNone(child.poll())

    def test_missing_install(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(Path, "home", return_value=Path(tmp)), patch("os.getuid", return_value=501):
            with self.assertRaisesRegex(ValueError, "desktop pair"):
                api["main"](None)

    def test_one_tunnel_across_gateway_restart_and_agent_switch(self):
        from io import StringIO
        import shutil
        from unittest.mock import MagicMock
        with tempfile.TemporaryDirectory() as tmp, contextlib.ExitStack() as stack:
            home = Path(tmp)
            stack.enter_context(patch.dict(os.environ, {"HOME": tmp, "XDG_CONFIG_HOME": tmp + "/.config"}))
            stack.enter_context(patch("sys.platform", "linux"))
            stack.enter_context(patch("os.getuid", return_value=home.stat().st_uid or 501))
            if home.stat().st_uid == 0:
                self.skipTest("The launcher refuses root-owned installations")
            folder = home / ".local/share/desqlo/quickstart"
            files = {folder / "ubuntu-pair": "8090\nfixture\n", folder / "gateway.db": "",
                     home / ".config/desqlo-agent/config.json": '{"server_url":"http://127.0.0.1:8090"}',
                     home / ".local/share/desqlo/operator/browser.json": "{}"}
            for role in ("server", "agent"):
                exe, ui = api["installed"](home, role)
                ui.mkdir(mode=0o700, parents=True)
                shutil.copyfile(Path(__file__).resolve().parents[1] / "scripts/quickstart.py", ui / "quickstart.py")
                files[exe] = ""
            for path, value in files.items():
                path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
                path.write_text(value)
                path.chmod(0o600)
            stack.enter_context(patch("shutil.which", return_value="/fixture/cloudflared"))
            stack.enter_context(patch("subprocess.check_output", return_value="fixture"))
            stack.enter_context(patch("socket.socket"))
            stack.enter_context(patch("select.select", return_value=([1], [], [])))
            calls = []

            def launch(group, argv, env, pattern):
                process = MagicMock()
                process.poll.return_value = None
                group.callback(api["stop"], process)
                calls.append((argv, env, process))
                return process, "https://fixture.trycloudflare.com"

            stack.enter_context(patch.dict(api["main"].__globals__, {"launch": launch}))
            stack.enter_context(contextlib.redirect_stdout(StringIO()))
            api["main"](StringIO("SHARE\nv\ns\nm\nr\nq\n"))
            self.assertEqual(len(calls), 5)
            self.assertEqual(calls[1][0], calls[4][0])
            self.assertEqual(calls[1][0][-1], "https://fixture.trycloudflare.com")
            self.assertEqual(calls[2][1]["DESQLO_HOST_PROFILE"], "observer")
            self.assertEqual(calls[3][1]["DESQLO_HOST_PROFILE"], "paired-mfa")
            for _, _, proc in calls:
                self.assertTrue(proc.terminate.called)
