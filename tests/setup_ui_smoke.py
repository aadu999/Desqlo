"""Run with xvfb-run -a python3 tests/setup_ui_smoke.py /path/to/binaries."""
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import tempfile
import time
import tkinter as tk
from tkinter import messagebox, simpledialog, ttk, filedialog
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import setup_wizard
import freehand_task


def walk(widget):
    for child in widget.winfo_children():
        yield child
        yield from walk(child)


def exercise(window):
    errors = []
    messagebox.showerror = lambda *a, **kw: errors.append(a[0])
    messagebox.askokcancel = lambda *a, **kw: True
    password = secrets.token_hex(24)
    simpledialog.askstring = lambda *a, **kw: password
    widgets = list(walk(window))

    def press(title):
        next(w for w in walk(window) if isinstance(w, (tk.Button, ttk.Button))
             and w.cget("text").endswith(title)).invoke()
        window.update()
        assert not errors, errors

    window.update()
    port, name, address, secret = [w for w in widgets if type(w) is ttk.Entry][:4]
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        number = sock.getsockname()[1]
    port.delete(0, "end")
    port.insert(0, str(number))
    press("Start server")
    for _ in range(50):
        try:
            with socket.create_connection(("127.0.0.1", number), timeout=.1):
                break
        except OSError:
            time.sleep(.1)
    else:
        raise AssertionError("Gateway did not start")
    name.insert(0, "Test desktop")
    press("Create pairing code")
    popup = next(w for w in walk(window) if isinstance(w, tk.Toplevel))
    token = next(w for w in walk(popup) if isinstance(w, ttk.Entry)).get()
    popup.destroy()
    press("Agent")
    assert address.get() == f"http://localhost:{number}"
    secret.insert(0, token)
    press("Pair this computer")
    assert not secret.get()
    assert any(w.cget("text").startswith("Compare on first connection") for w in widgets
               if isinstance(w, tk.Label))
    sharing = next(w for w in widgets if isinstance(w, ttk.Combobox) and "Encrypted Aether" in w["values"])
    assert sharing.get() == "Local preview only"
    sharing.set("Encrypted Aether")
    press("Detect local tools")
    assert sharing.get() == "Encrypted Aether"
    def wait_idle(role):
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            window.update()
            if setup_wizard.quickstart.local_state(role) == "Stopped":
                return
            time.sleep(.05)
        raise AssertionError(role + " did not stop")

    # Exercise the real observer with capture disabled, even on the test Mac.
    original = subprocess.Popen
    def headless(command, *args, **kw):
        if isinstance(command, list) and command[-1:] == ["run"]:
            command = command + ["--headless"]
        return original(command, *args, **kw)

    subprocess.Popen = headless
    try:
        for _ in range(2):
            press("Start view-only agent")
            assert setup_wizard.quickstart.local_state("agent") == "Running"
            time.sleep(.6)
            press("Stop agent")
            wait_idle("agent")
            assert setup_wizard.quickstart.local_state("server") == "Running"
    finally:
        subprocess.Popen = original
    # Only the public envelope crosses to the launcher. The QR seed stays local.
    import base64, hashlib, importlib.util
    import json
    from unittest.mock import patch
    device = secrets.token_bytes(32)
    payload = bytes([1]) + device + secrets.token_bytes(32)
    code = base64.urlsafe_b64encode(payload + hashlib.sha256(payload).digest()[:8]).decode().rstrip("=")
    with patch.object(simpledialog, "askstring", return_value=code), patch.object(
            subprocess, "check_output", return_value=hashlib.sha256(device).digest().hex(":")):
        press("Browser access")
    popup = next(w for w in walk(window) if isinstance(w, tk.Toplevel))
    if importlib.util.find_spec("qrcode"):
        assert any(isinstance(w, tk.Canvas) and len(w.find_all()) > 200 for w in walk(popup))
    key, digits = [w for w in walk(popup) if isinstance(w, ttk.Entry)]
    seed = base64.b32decode(key.get())
    with patch.object(setup_wizard.time, "time", return_value=60):
        digits.insert(0, setup_wizard.pairing_code(seed, 2))
        press("Verify and pair")
    record = Path.home() / ".local/share/desqlo/operator/browser.json"
    assert base64.b64decode(json.loads(record.read_text())["totp"]) == seed
    press("Browser access")
    assert not record.exists()
    press("Stop server")
    wait_idle("server")
    assert not errors
    with socket.socket() as sock:
        assert sock.connect_ex(("127.0.0.1", number)) != 0
    assert (Path.home() / "agent.json").exists()
    print("Verified agent restart, independent Stop buttons and port release")
    press("Engineering tools")
    tree = next(w for w in walk(window) if isinstance(w, ttk.Treeview))
    assert "freehand" in tree.get_children()
    tree.selection_set("freehand")
    window.update()
    messagebox.askokcancel = lambda *a, **kw: False
    press("Review install")
    press("Done")
    tool = Path.home() / "freehand"
    tool.write_text("#!/bin/sh\ntouch launched\n")
    tool.chmod(0o700)
    project = Path.home() / "sample project"
    project.mkdir()
    os.environ["PATH"] = str(Path.home()) + os.pathsep + os.environ["PATH"]
    press("Set up FreeHand")
    press("Detect FreeHand")
    popup = next(w for w in walk(window) if isinstance(w, tk.Toplevel))
    exe, folder, cmd = [w for w in walk(popup) if isinstance(w, ttk.Entry)]
    assert exe.get() == str(tool)
    folder.insert(0, str(project))
    press("Save settings")
    assert freehand_task.read_profile() == (str(tool), str(project))
    filedialog.askopenfilename = lambda **kw: "/inbox/Example task.json"
    press("Choose task")
    assert cmd.get().endswith("--configured '/inbox/Example task.json'")
    press("Done")
    press("Set up FreeHand")
    popup = next(w for w in walk(window) if isinstance(w, tk.Toplevel))
    assert [w.get() for w in walk(popup) if isinstance(w, ttk.Entry)][:2] == [str(tool), str(project)]
    press("Forget settings")
    assert not freehand_task.profile_path().exists()
    assert not (project / "launched").exists()
    press("Done")
    press("Server")
    window.destroy()


if __name__ == "__main__":
    os.umask(0o077)
    tk.Tk.mainloop = exercise
    with tempfile.TemporaryDirectory() as home:
        binaries = Path(sys.argv[1]).resolve()
        for key in list(os.environ):
            if key.startswith(("DESQLO_", "XDG_")):
                del os.environ[key]
        os.environ["HOME"] = str(Path(home).resolve())
        os.environ["DESQLO_AGENT_CONFIG"] = str(Path(home) / "agent.json")
        setup_wizard.run(SimpleNamespace(bin_dir=binaries, db=None, native_frame=sys.platform == "darwin"))
