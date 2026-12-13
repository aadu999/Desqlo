"""Local Desqlo setup and offline QR pairing. Requires Python Tk."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
from urllib.parse import urlsplit

import quickstart

ROOT = Path(__file__).resolve().parents[1]
TOKEN = re.compile(r"DESQLO_ENROLL_[a-f0-9]{48}")


def origin(text):
    text = text.strip().rstrip("/")
    url = urlsplit(text)
    if (not url.hostname or url.username is not None or url.path or url.query or url.fragment
            or url.port == 0 or not text.isascii() or re.search(r"[\s\\%?#]", text)
            or not (url.scheme == "https" or
                    url.scheme == "http" and url.hostname in ("localhost", "127.0.0.1", "::1"))):
        raise ValueError("Use a trusted HTTPS origin or HTTP on localhost.")
    return text


def qr_matrix(token):
    if not TOKEN.fullmatch(token):
        raise ValueError("Invalid pairing token.")
    import qrcode
    qr = qrcode.QRCode(border=4)
    qr.add_data(token)
    qr.make(fit=True)
    return qr.get_matrix()


def binary(name, directory):
    if directory:
        return directory.resolve() / name
    if name == "desqlo-agent" and not (ROOT / "bin" / name).exists() and (ROOT / "bin/desqlo-agent-headless").is_file():
        return ROOT / "bin/desqlo-agent-headless"
    for path in [ROOT / "bin" / name, ROOT / "target/release" / name,
                 Path.home() / ".local/share/desqlo/quickstart/bin" / name]:
        if path.is_file():
            return path
    return shutil.which(name) or name


def run(args):
    from tkinter import Tk, StringVar, BooleanVar, Canvas, ttk, messagebox, simpledialog
    window = Tk()
    window.title("Desqlo · Setup")
    window.geometry("640x740")
    window.minsize(600, 710)
    theme = ttk.Style()
    theme.theme_use("clam")
    bg, panel, accent, ink = "#101820", "#1c2a37", "#6de1c4", "#edf3f8"
    theme.configure(".", background=bg, foreground=ink, font=("DejaVu Sans", 10))
    theme.configure("TNotebook", borderwidth=0, tabmargins=0)
    theme.configure("TNotebook.Tab", background=panel, padding=(14, 9))
    theme.map("TNotebook.Tab", foreground=[("selected", accent)], background=[("selected", bg)])
    theme.configure("TEntry", foreground=ink, fieldbackground=panel, insertcolor=ink,
                    bordercolor=panel, lightcolor=panel, darkcolor=panel, padding=7)
    theme.configure("TButton", background=accent, foreground=bg, padding=(12, 7), borderwidth=0)
    theme.map("TButton", background=[("active", "#9ef5de"), ("pressed", "#5fcfb4")])
    theme.map("TCheckbutton", background=[("active", panel)])
    theme.configure("TCheckbutton", indicatorbackground=panel, indicatorforeground=accent)
    folder = Path.home() / ".local/share/desqlo/quickstart"
    db = args.db or folder / "gateway.db"
    server = binary("desqlo-server", args.bin_dir)
    agent = binary("desqlo-agent", args.bin_dir)
    children = []
    area = ttk.Frame(window, padding=24)
    area.pack(fill="both", expand=True)
    ttk.Label(area, text="Desqlo   /   Setup", font=("DejaVu Sans", 17, "bold")).pack(anchor="w")
    tabs = ttk.Notebook(area)
    tabs.pack(fill="both", expand=True, pady=12)
    gateway, host = (ttk.Frame(tabs, padding=16) for _ in range(2))
    tabs.add(gateway, text="  Gateway  ")
    tabs.add(host, text="  Add this computer  ")

    def label(parent, text):
        ttk.Label(parent, text=text, wraplength=500, justify="left").pack(anchor="w", pady=5)

    def entry(parent, value="", secret=False):
        field = ttk.Entry(parent, show="•" if secret else "", exportselection=False)
        field.insert(0, value)
        field.pack(fill="x", pady=4)
        return field

    def button(parent, text, fn):
        def guarded():
            try:
                fn()
            except FileNotFoundError:
                messagebox.showerror("Missing program", "Use a Desqlo release archive or specify --bin-dir.")
            except (OSError, subprocess.SubprocessError, ImportError, KeyError, ValueError, SystemExit) as exc:
                messagebox.showerror("Setup stopped", str(exc))
        ttk.Button(parent, text=text, command=guarded).pack(anchor="w", pady=6)

    def launch(program, env):
        proc = subprocess.Popen(program, env=env)
        children.append(proc)
        def monitor():
            if proc.poll() is None:
                window.after(1000, monitor)
            elif proc.returncode:
                messagebox.showerror("Process stopped", "Check the terminal for configuration or port errors.")
        window.after(1000, monitor)
        return proc

    def start():
        if any(p.poll() is None and p.args[0] == server for p in children):
            raise ValueError("The local gateway is already running.")
        folder.mkdir(mode=0o700, parents=True, exist_ok=True)
        quickstart.private(folder)

        def prompt(title):
            value = simpledialog.askstring("Local admin · 12+ characters", title, show="•", parent=window)
            if value is None:
                raise ValueError("Setup cancelled.")
            return value

        quickstart.initialize(server, folder, prompt)
        launch([server, "--db", db, "serve", "--listen", "127.0.0.1:8090", "--rp-id", "localhost",
                "--rp-origin", "http://localhost:8090"], dict(os.environ, DESQLO_REQUIRE_STEPUP="true"))
        status.set("Open http://localhost:8090 as admin and register a security key.")

    def issue():
        if not db.is_file() or db.is_symlink():
            raise ValueError("Start the gateway first or select an existing gateway database.")
        if not args.db:
            quickstart.private(folder)
            quickstart.private(db)
        if not name.get().strip():
            raise ValueError("Enter a device name.")
        token = subprocess.check_output([server, "--db", db, "add-device", "--pair", "--", name.get()],
                                        text=True, timeout=15).strip()
        if not TOKEN.fullmatch(token):
            raise ValueError("Check gateway version.")
        ticket.delete(0, "end")
        ticket.insert(0, token)
        canvas.delete("all")
        if issue.timer:
            window.after_cancel(issue.timer)
        def expire():
            ticket.delete(0, "end")
            canvas.delete("all")
            issue.timer = None
        issue.timer = window.after(300000, expire)
        try:
            matrix = qr_matrix(token)
        except ImportError:
            canvas.create_text(130, 90, width=230, text="QR support unavailable. Install python3-qrcode or transfer the token privately.")
            return
        scale = 260 // len(matrix)
        offset = (260 - scale * len(matrix)) // 2
        for y, row in enumerate(matrix):
            for x, dark in enumerate(row):
                if dark:
                    a, b = offset+x*scale, offset+y*scale
                    canvas.create_rectangle(a, b, a+scale, b+scale, fill="black", width=0)

    issue.timer = None
    status = StringVar(value="Existing gateway database" if args.db else "Local only · Closing this window stops processes started here.")
    ttk.Label(gateway, textvariable=status, wraplength=490).pack(anchor="w")
    if not args.db:
        button(gateway, "Start local gateway", start)
    label(gateway, "Device name")
    name = entry(gateway)
    button(gateway, "Create five-minute pairing code", issue)
    label(gateway, "Keep this single-use code private. Earlier codes remain valid until used or expired.")
    ticket = entry(gateway)
    canvas = Canvas(gateway, width=260, height=260, bg="white", highlightthickness=0)
    canvas.pack()

    label(host, "1    Confirm the gateway address. Localhost works only on this computer.")
    address = entry(host, "http://localhost:8090")
    label(host, "2    Scan with a keyboard-style QR reader or paste the private token.")
    secret = entry(host, secret=True)
    result = StringVar()
    def enroll():
        url = origin(address.get())
        token = secret.get().strip()
        if not TOKEN.fullmatch(token):
            raise ValueError("Invalid pairing token.")
        if not messagebox.askokcancel("Confirm gateway", f"Enroll this computer with {url}?"):
            return
        secret.delete(0, "end")
        output = subprocess.check_output([agent, "enroll", "--server", url, "--token-stdin"],
                                         input=token, text=True, timeout=45)
        result.set("Compare this fingerprint on first connection\n" + output.strip().splitlines()[-1])

    button(host, "Enroll this computer", enroll)
    ttk.Label(host, textvariable=result, wraplength=485).pack(anchor="w")
    preview = StringVar()
    def inspect():
        data = json.loads(subprocess.check_output([agent, "inspect"], timeout=10))
        preview.set(("Desktop build" if data["desktop"] else "Headless build (no desktop capture)") +
                    " · Launchers found locally\n" + (", ".join(data["launchers"]) or "None detected"))
    label(host, "3    Preview supported AI tools before sharing their names.")
    button(host, "Detect local agent tools", inspect)
    ttk.Label(host, textvariable=preview, wraplength=485).pack(anchor="w")
    share = BooleanVar()
    ttk.Checkbutton(host, text="Report supported launcher names to the gateway", variable=share).pack(anchor="w", pady=10)

    def observe():
        if any(p.poll() is None and p.args[0] == agent for p in children):
            raise ValueError("Agent already running here.")
        env = dict(os.environ, DESQLO_HOST_PROFILE="observer", DESQLO_DISCOVER_AGENTS=str(int(share.get())))
        env.pop("DESQLO_OPERATOR_UNTIL", None)
        launch([agent, "run"], env)
    button(host, "Start view-only agent", observe)
    label(host, "When capture is available, the owner can view screen contents. Close this window to stop the agent. No background service is installed.")
    try:
        window.mainloop()
    finally:
        for child in reversed(children):
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()


if __name__ == "__main__":
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--db", type=Path, help="Issue tokens for an existing managed gateway database")
    parser.add_argument("--bin-dir", type=Path, help="Directory of trusted agent and gateway executables")
    try:
        run(parser.parse_args())
    except ImportError:
        sys.exit("Install Python Tk to use the graphical wizard.")
