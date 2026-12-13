"""Run with xvfb-run -a python3 tests/setup_ui_smoke.py /path/to/binaries."""
import os
from pathlib import Path
import secrets
import socket
import sys
import tempfile
import time
import tkinter as tk
from tkinter import messagebox, simpledialog, ttk
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import setup_wizard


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
        next(w for w in widgets if isinstance(w, (tk.Button, ttk.Button))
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
    press("Detect local tools")
    press("Server")
    press("Stop server")
    window.destroy()


if __name__ == "__main__":
    os.umask(0o077)
    tk.Tk.mainloop = exercise
    with tempfile.TemporaryDirectory() as home:
        binaries = Path(sys.argv[1]).resolve()
        for key in list(os.environ):
            if key.startswith(("DESQLO_", "XDG_")):
                del os.environ[key]
        os.environ["HOME"] = home
        setup_wizard.run(SimpleNamespace(bin_dir=binaries, db=None, native_frame=False))
