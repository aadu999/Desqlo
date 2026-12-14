"""Local Desqlo setup and offline QR pairing. Requires Python Tk."""
import argparse
import base64
import hashlib
import hmac
import time
import secrets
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


AI_PROVIDERS = ("OpenAI", "Anthropic", "Gemini", "NVIDIA", "Groq")


def provider_files(provider):
    if provider not in AI_PROVIDERS:
        raise ValueError("Choose a supported provider.")
    folder = Path.home() / ".local/share/desqlo/providers"
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    quickstart.private(folder)
    return folder / (provider + ".model"), folder / (provider + ".key")


def save_provider(provider, model, key):
    import tempfile
    model_path, key_path = provider_files(provider)
    if not re.fullmatch(r"[!-~]{1,128}", model):
        raise ValueError("Enter a provider model ID without spaces.")
    if not key:
        if not key_path.is_file():
            raise ValueError("Enter an API key for this provider.")
        quickstart.private(key_path)
    elif not re.fullmatch(r"[!-~]{1,4096}", key):
        raise ValueError("Check the API key format.")
    with tempfile.TemporaryDirectory(dir=model_path.parent) as folder:
        for path, value in [(key_path, key), (model_path, model)]:
            if value:
                temp = Path(folder) / path.name
                temp.write_text(value, encoding="ascii")
                temp.chmod(0o600)
                os.replace(temp, path)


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


def checked_browser(text, fingerprint):
    if len(text) > 1024:
        raise ValueError("Paste only the public browser record.")
    text = text.strip()
    if text.startswith("{"):
        record = json.loads(text)
    else:
        if not re.fullmatch(r"[A-Za-z0-9_-]{98}", text):
            raise ValueError("Copy the entire browser pairing code from Operator key.")
        data = base64.urlsafe_b64decode(text + "==")
        if (data[0] != 1 or base64.urlsafe_b64encode(data).decode().rstrip("=") != text or
                not hmac.compare_digest(data[65:], hashlib.sha256(data[:65]).digest()[:8])):
            raise ValueError("The browser pairing code is damaged or unsupported.")
        record = {"device": base64.b64encode(data[1:33]).decode(),
                  "operator": base64.b64encode(data[33:65]).decode()}
    if not isinstance(record, dict) or set(record) != {"device", "operator"}:
        raise ValueError("Expected device and operator public keys.")
    for key in record.values():
        if not isinstance(key, str) or len(base64.b64decode(key, validate=True)) != 32:
            raise ValueError("Invalid public key.")
    if hashlib.sha256(base64.b64decode(record["device"])).digest().hex(":") != fingerprint:
        raise ValueError("The browser selected a different computer.")
    return record


def comparison_code(record):
    data = bytes([1]) + base64.b64decode(record["device"]) + base64.b64decode(record["operator"])
    return hashlib.sha256(data).digest()[:8].hex(" ", 2)


def pairing_code(seed, step):
    digest = hmac.digest(seed, step.to_bytes(8, "big"), "sha1")
    offset = digest[-1] & 15
    return f"{(int.from_bytes(digest[offset:offset+4], 'big') & 0x7fffffff) % 1000000:06d}"


def save_browser(path, record, seed, digits):
    step = int(time.time()) // 30
    if not digits.isascii() or not hmac.compare_digest(pairing_code(seed, step), digits):
        raise ValueError("Code did not match. Check the clock and use the latest code.")
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    quickstart.private(path.parent)
    if path.exists() or path.is_symlink():
        raise ValueError("Revoke the current browser before replacing it.")
    # Do not accept the pairing code a second time for a remote session.
    import tempfile
    with tempfile.TemporaryDirectory(dir=path.parent) as folder:
        state = Path(folder) / "state"
        state.write_bytes(step.to_bytes(8, "big") + bytes(8))
        state.chmod(0o600)
        private = Path(folder) / "record"
        private.write_text(json.dumps(dict(record, totp=base64.b64encode(seed).decode())))
        private.chmod(0o600)
        os.replace(state, str(path) + ".attempts")
        os.link(private, path)


def run(args):
    import tkinter as tk
    from tkinter import ttk, messagebox, simpledialog
    from setup_ui import Shell, BG, TEXT, MINT, row, label, field, button

    page_name = getattr(args, "page", None)
    ui = Shell(args.native_frame, page_name)
    window = ui.root
    folder = Path.home() / ".local/share/desqlo/quickstart"
    db = args.db or folder / "gateway.db"
    server = binary("desqlo-server", args.bin_dir)
    agent = binary("desqlo-agent", args.bin_dir)
    agent_only = page_name == "Agent" and args.bin_dir and not server.is_file()
    children = {}
    gateway = ui.page("Server", "Your gateway", "Run a private console on this computer and pair devices with a single-use code.")
    host = ui.page("Agent", "Share this computer", "Connect to your gateway and choose what the owner can see. Remote control stays off.")

    def hint(parent, text):
        item = label(parent, text, 13, wraplength=555)
        item.pack(fill="x", pady=(7, 10))
        return item

    def heading(parent, text):
        label(parent, text, 18, TEXT, True).pack(fill="x", pady=(13, 4))

    def notice(parent):
        item = label(parent, color=MINT, wraplength=550)
        item.pack(fill="x", pady=(7, 2))
        return lambda text:item.configure(text=text)

    def action(parent, text, fn, primary=False):
        def guarded():
            try:
                fn()
            except FileNotFoundError:
                messagebox.showerror("Missing component", "Check your installation and --bin-dir.", parent=window)
            except (OSError, subprocess.SubprocessError, ImportError, KeyError, ValueError, SystemExit) as exc:
                messagebox.showerror("Setup stopped", str(exc), parent=window)
        return button(parent, text, guarded, primary)

    stops, indicators, stopping = {}, {}, {}

    def launch(key, program, env):
        owner = quickstart.LocalProcess(key)
        try:
            children[key] = (subprocess.Popen(program, env=env), owner)
        except BaseException:
            owner.close()
            raise
        refresh_processes()

    def request_stop(key):
        state = quickstart.local_state(key)
        if state == "Paired" and not messagebox.askokcancel(
                "Stop both processes?", "Setup runs this server and agent together. "
                "Stopping either disconnects viewers and stops both. Pairing is saved.", parent=window):
            return
        quickstart.local_state(key, stop_if=state)
        refresh_processes()

    def refresh_processes():
        for key, control in stops.items():
            report = status if key == "server" else agent_status
            if key in children:
                child, owner = children[key]
                if child.poll() is not None:
                    owner.close()
                    del children[key]
                    stopping.pop(key, None)
                    report("Stopped. Pairing saved." if child.returncode == 0 else
                           f"Exited with code {child.returncode}. Check the terminal for details.")
                elif owner.requested():
                    if key not in stopping:
                        child.terminate()
                        stopping[key] = time.monotonic()
                        report("Stopping…")
                    elif time.monotonic() - stopping[key] > 8:
                        report("Still stopping. Close this window to finish shutdown.")
            try:
                state = quickstart.local_state(key)
            except (SystemExit, ValueError, OSError):
                state = "Unavailable"
            indicators[key].configure(text=state)
            control.configure(state="normal" if state in ("Running", "Paired") else "disabled")
            idle = state == "Stopped"
            if key == "agent":
                for item in (observe_btn, paired_btn):
                    item.configure(state="normal" if idle else "disabled")
                share_box.configure(state="readonly" if idle else "disabled")
            elif not args.db:
                for item in (start_btn, port):
                    item.configure(state="normal" if idle else "disabled")

    def poll_processes():
        refresh_processes()
        window.after(300, poll_processes)

    for role in ("server", "agent"):
        stops[role] = action(ui.bar, "Stop " + role, lambda key=role: request_stop(key))
        stops[role].pack_configure(padx=(12, 6))
        indicators[role] = label(ui.bar, size=12, color=MINT)
        indicators[role].pack(side="left")

    def port_url():
        value = port.get().strip()
        if not value.isascii() or not value.isdecimal() or not 1024 <= int(value) <= 65535:
            raise ValueError("Choose a port from 1024 to 65535.")
        return f"http://localhost:{int(value)}"

    local_url = "http://localhost:8090"
    destination = None

    def start_server():
        nonlocal local_url
        url = port_url()
        folder.mkdir(mode=0o700, parents=True, exist_ok=True)
        quickstart.private(folder)

        def prompt(title):
            value = simpledialog.askstring("Local admin · 12+ characters", title, show="•", parent=window)
            if value is None:
                raise ValueError("Setup cancelled.")
            return value

        quickstart.initialize(server, folder, prompt)
        launch("server", [server, "--db", db, "serve", "--listen", "127.0.0.1:"+str(urlsplit(url).port),
                          "--rp-id", "localhost", "--rp-origin", url],
               dict(os.environ, DESQLO_REQUIRE_STEPUP="true"))
        port.configure(state="disabled")
        status(f"Starting {url} · Sign in as admin and register a security key.")
        for entry in (address, destination):
            if entry is not None and entry.get() == local_url:
                entry.delete(0, "end")
                entry.insert(0, url)
        local_url = url

    def issue():
        if not db.is_file() or db.is_symlink():
            raise ValueError("Start the server first or select an existing gateway database.")
        if not args.db:
            quickstart.private(folder)
            quickstart.private(db)
        if not name.get().strip():
            raise ValueError("Enter a device name.")
        token = subprocess.check_output([server, "--db", db, "add-device", "--pair", "--", name.get()],
                                        text=True, timeout=15).strip()
        if not TOKEN.fullmatch(token):
            raise ValueError("Check gateway version.")
        popup = tk.Toplevel(window, bg=BG, padx=24, pady=20)
        popup.title("Private pairing code")
        popup.transient(window)
        popup.grab_set()
        heading(popup, name.get().strip())
        hint(popup, "Single use · Expires in five minutes. Closing this view does not revoke the code.")
        try:
            matrix = qr_matrix(token)
        except ImportError:
            hint(popup, "Install python3-qrcode for QR support or transfer the token privately.")
        else:
            scale = 260 // len(matrix)
            side = scale * len(matrix)
            canvas = tk.Canvas(popup, width=side, height=side, bg="white", highlightthickness=0)
            canvas.pack(pady=12)
            for y, line in enumerate(matrix):
                for x, dark in enumerate(line):
                    if dark:
                        canvas.create_rectangle(x*scale, y*scale, (x+1)*scale, (y+1)*scale, fill="black", width=0)
        code = field(row(popup), "Private token", token, width=65)
        code.configure(state="readonly")
        button(row(popup, (18, 0)), "Done", popup.destroy, True)
        popup.after(300000, popup.destroy)
        popup.bind("<Escape>", lambda e:popup.destroy())

    heading(gateway, "Local server" if not args.db else "Existing server")
    if not args.db:
        server_line = row(gateway, (8, 0))
        port = field(server_line, "Port", "8090", width=7)
        start_btn = action(server_line, "Start server", start_server, True)
        start_btn.pack_configure(anchor="s")
        import webbrowser
        action(server_line, "Command Center", lambda: webbrowser.open(port_url())).pack_configure(anchor="s")
    status = notice(gateway)
    if args.db:
        status("Pairing only · " + str(db))
    else:
        status("Local only · http://localhost:8090")
        port.bind("<KeyRelease>", lambda e:status("Local only · http://localhost:" + port.get().strip()))
        hint(gateway, "This starts a separate user gateway. Closing setup stops it. For an existing system service, open Command Center instead.")
    def providers():
        popup = tk.Toplevel(window, bg=BG, padx=20, pady=16)
        popup.title("AI providers")
        popup.transient(window)
        heading(popup, "AI providers")
        hint(popup, "Choose a provider and its exact model ID. The gateway saves the key in a private local file. All gateways under this user share these settings.")
        choice = ttk.Combobox(row(popup), values=AI_PROVIDERS, state="readonly", width=32)
        choice.pack(side="left")
        choice.current(0)
        model = field(row(popup), "Model ID", width=44)
        secret = field(row(popup), "API key", secret=True, width=44)
        status_line = notice(popup)

        def load(*_):
            model.delete(0, "end")
            secret.delete(0, "end")
            saved, key = provider_files(choice.get())
            if saved.is_file() and not saved.is_symlink() and saved.stat().st_size <= 128:
                model.insert(0, saved.read_text())
            status_line("Key saved · leave blank to keep it" if key.is_file() else "No key saved")

        def save():
            save_provider(choice.get(), model.get().strip(), secret.get().strip())
            load()
            status_line("Saved locally · reopen Ask Desqlo to select this model")

        def forget():
            if messagebox.askokcancel("Remove provider", "Remove the saved model and local API key for " + choice.get() + "?", parent=popup):
                for path in provider_files(choice.get()):
                    path.unlink(missing_ok=True)
                load()

        choice.bind("<<ComboboxSelected>>", load)
        buttons = row(popup)
        action(buttons, "Save provider", save, True)
        action(buttons, "Remove provider", forget)
        action(buttons, "Done", popup.destroy)
        load()

    action(row(gateway), "AI providers", providers)
    heading(gateway, "Pair a device")
    hint(gateway, "Create one code for each computer or workspace. Only someone you trust should see it.")
    name = field(row(gateway, (2, 14)), "Device name")
    action(row(gateway), "Create pairing code", issue)
    hint(gateway, "Codes expire after five minutes. Verify the fingerprint when connecting for the first time.")

    def enroll(url, token, config=None):
        url = origin(url)
        if not TOKEN.fullmatch(token):
            raise ValueError("Scan or paste a valid pairing token.")
        if not messagebox.askokcancel("Confirm gateway", f"Enroll with {url}?", parent=window):
            return None
        cmd = [agent] + (["--config", config] if config else [])
        output = subprocess.check_output([*cmd, "enroll", "--server", url, "--token-stdin"],
                                         input=token, text=True, timeout=45)
        return output.strip().splitlines()[-1].strip()

    def pair(config=None):
        token = secret.get().strip()
        secret.delete(0, "end")
        fingerprint = enroll(address.get(), token, config)
        if fingerprint:
            result("Compare on first connection · " + fingerprint)
        return fingerprint

    def inspect():
        data = json.loads(subprocess.check_output([agent, "inspect"], timeout=10))
        preview(("Desktop build" if data["desktop"] else "Headless build · No desktop capture") +
                "   /   " + (", ".join(data["launchers"]) or "No supported launchers found"))

    browser_file = Path.home() / ".local/share/desqlo/operator/browser.json"

    def browser_access():
        if browser_file.exists():
            if messagebox.askokcancel("Revoke browser", "Remove the paired browser and close any active MFA operator session?", parent=window):
                quickstart.private(browser_file.parent)
                browser_file.unlink()
                agent_status("Browser revoked. Restart in view-only mode or pair a new browser.")
            return
        if quickstart.local_state("agent") != "Stopped":
            raise ValueError("Stop screen sharing before displaying the private setup key.")
        raw = simpledialog.askstring("Pair browser", "Paste the browser pairing code from Operator key.", parent=window)
        if not raw:
            return
        fingerprint = subprocess.check_output([agent, "fingerprint"], text=True, timeout=10).strip()
        record = checked_browser(raw, fingerprint)
        if not messagebox.askokcancel("Verify browser", "Compare this value with the browser. Cancel if it differs.\n\n" +
                comparison_code(record) + "\n\nThis browser plus a code grants shell, files and desktop control for 30 minutes per connection. Stop all other screen sharing before continuing.", parent=window):
            return
        seed = secrets.token_bytes(20)
        key = base64.b32encode(seed).decode()
        popup = tk.Toplevel(window, bg=BG, padx=22, pady=16)
        popup.title("Private authenticator setup")
        popup.transient(window)
        popup.grab_set()
        heading(popup, "Add a verification code")
        hint(popup, "Scan with your authenticator or enter the key manually. Never share this QR or key.")
        try:
            import qrcode
        except ImportError:
            hint(popup, "QR unavailable. Use the manual key or install the Python qrcode package.")
        else:
            qr = qrcode.QRCode(border=4)
            qr.add_data("otpauth://totp/Desqlo:Browser-" + fingerprint.replace(":", "")[:10] + "?secret=" + key + "&issuer=Desqlo&digits=6&period=30")
            qr.make(fit=True)
            matrix = qr.get_matrix()
            side = len(matrix) * 4
            canvas = tk.Canvas(popup, width=side, height=side, bg="white", highlightthickness=0)
            canvas.pack(pady=8)
            for y, line in enumerate(matrix):
                for x, dark in enumerate(line):
                    if dark:
                        canvas.create_rectangle(4*x,4*y,4*x+4,4*y+4,fill="black",width=0)
        field(row(popup), "Manual setup key", key, width=40).configure(state="readonly")
        digits = field(row(popup), "Current six-digit code", secret=True)

        def finish():
            save_browser(browser_file, record, seed, digits.get().strip())
            popup.destroy()
            agent_status("Paired. Start with MFA and use a new code on the dashboard.")

        action(row(popup, (12, 0)), "Verify and pair", finish, True)
        popup.after(180000, popup.destroy)

    def observe(paired=False):
        if paired and not browser_file.is_file():
            raise ValueError("Use Browser access to pair your browser first.")
        env = dict(os.environ, DESQLO_HOST_PROFILE="observer", DESQLO_DISCOVER_AGENTS=sharing[share.get()])
        if paired:
            env.update(DESQLO_HOST_PROFILE="paired-mfa", DESQLO_OPERATOR_KEY_FILE=str(browser_file))
        env.pop("DESQLO_OPERATOR_UNTIL", None)
        launch("agent", [agent, "run"], env)
        agent_status("Agent process started. Verify connectivity in the console.")

    fields = row(host)
    address = field(fields, "Gateway address", "http://localhost:8090", width=23)
    secret = field(fields, "Pairing token", secret=True, width=19)
    hint(host, "Use HTTPS for a remote server. Paste the code or scan it with a keyboard-style reader.")
    action(row(host), "Pair this computer", pair)
    result = notice(host)
    heading(host, "Agent discovery")
    actions = row(host, (7, 0))
    action(actions, "Detect local tools", inspect)
    sharing = {"Local preview only": "0", "Encrypted Aether": "encrypted", "Dashboard and Aether": "1"}
    share = tk.StringVar(value="Local preview only")
    share_box = ttk.Combobox(actions, textvariable=share, state="readonly", values=list(sharing), width=23)
    share_box.pack(side="left")
    preview = notice(host)
    preview("Dashboard sharing makes tool names visible to the gateway. Neither mode allows launches.")
    def setup_freehand():
        import freehand_task
        freehand_task.setup(window)

    def setup_tools():
        import tool_setup
        tool_setup.setup(window)

    engineering = row(host)
    action(engineering, "Engineering tools", setup_tools)
    action(engineering, "Set up FreeHand", setup_freehand)
    plist = Path.home() / "Library/LaunchAgents/one.desqlo.agent.plist"
    if sys.platform == "darwin" and plist.is_file():
        def stop_service():
            if messagebox.askokcancel("Stop login agent", "Disconnect the background agent until the next login?", parent=window):
                subprocess.run(["/bin/launchctl", "bootout", f"gui/{os.getuid()}/one.desqlo.agent"],
                               check=True, timeout=15)
                agent_status("Login agent stopped.")
        action(row(host), "Stop login agent", stop_service)
    if sys.platform == "darwin":
        def permissions():
            import ctypes
            graphics = ctypes.CDLL("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
            services = ctypes.CDLL("/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices")
            capture = graphics.CGPreflightScreenCaptureAccess
            control = services.AXIsProcessTrusted
            capture.restype = control.restype = ctypes.c_bool
            if not capture():
                pane, feature = "ScreenCapture", "Screen & System Audio Recording"
            elif not control():
                pane, feature = "Accessibility", "Accessibility"
            else:
                messagebox.showinfo("Mac permissions", "Screen recording and Accessibility are enabled.", parent=window)
                return
            if messagebox.askokcancel("Mac permissions", f"Enable {feature} for this Desqlo app in Privacy & Security. "
                                      "Quit and reopen the app after changing permissions. Open Settings?", parent=window):
                subprocess.run(["/usr/bin/open", "x-apple.systempreferences:com.apple.preference.security?Privacy_" + pane], check=True)
        action(row(host), "Check Mac permissions", permissions)
    heading(host, "Session access")
    hint(host, "Already paired? Start here. The owner can see your screen when capture is available. Closing setup stops this agent.")
    controls = row(host)
    observe_btn = action(controls, "Start view-only agent", observe, True)
    action(controls, "Browser access", browser_access)
    paired_btn = action(controls, "Start with MFA", lambda: observe(True))
    agent_status = notice(host)

    if sys.platform.startswith("linux") and Path(__file__).with_name("virtual-desktop.sh").is_file():
        import workspaces as ws
        page = ui.page("Workspaces", "Virtual desktops", "Keep independent Linux desktops running after setup closes. Each needs its own pairing code.")
        workspace_name = tk.StringVar()

        def choose(line, title, values, variable=None, editable=False):
            frame = tk.Frame(line, bg=BG)
            frame.pack(side="left", expand=True, fill="x", padx=(0, 12))
            label(frame, title, 13, TEXT, True).pack(fill="x", pady=(0,8))
            box = ttk.Combobox(frame, values=values, state="normal" if editable else "readonly",
                               textvariable=variable, width=14)
            box.pack(fill="x")
            if values:
                box.current(0)
            return box

        options = row(page)
        selector = choose(options,"Workspace name",[],workspace_name,True)
        size = choose(options,"Resolution",ws.SIZES)
        size.current(1)
        tool = choose(options,"Open at startup",["Desktop only", *[t for t in ws.TOOLS if shutil.which(t)]])
        hint(page, "Type a new name or select a saved workspace. Launchers open locally with a separate home. No credentials are copied.")
        pairing = row(page, (8, 0))
        destination = field(pairing, "Gateway address", address.get(), width=23)
        pairing_code = field(pairing, "New pairing token", secret=True, width=19)
        pairing_anchor = tk.Frame(page, bg=BG, height=1)
        pairing_anchor.pack(fill="x")
        info = notice(page)
        buttons = row(page, (10, 0))
        processes = {}

        def manage():
            key = workspace_name.get().strip()
            if key not in ws.names():
                target = ws.identity(key)
                token = pairing_code.get().strip()
                pairing_code.delete(0, "end")
                fingerprint = enroll(destination.get(), token, target)
                if fingerprint:
                    messagebox.showinfo("Compare on first connection", fingerprint, parent=window)
                    refresh()
                return
            if ws.status(key):
                if messagebox.askokcancel("Stop desktop", f"Stop {key}? Save open work first. Running applications will close.",parent=window):
                    ws.stop(key)
            else:
                chosen = tool.get() if tool.current()>0 else ""
                processes[key] = ws.start(key,agent,size.get(),chosen)
            refresh()

        main_btn = action(buttons, "Pair workspace", manage, True)
        heading(page, "Saved workspaces")
        summary = hint(page, "")
        hint(page, "View only · Files survive restarts. Desktops share this Linux account. Use separate accounts or VMs for untrusted work.")

        def refresh(*_):
            try:
                refresh_state()
            except (ValueError, OSError, SystemExit) as exc:
                main_btn.configure(state="disabled")
                info(str(exc))

        def refresh_state():
            main_btn.configure(state="normal")
            saved = ws.names()
            selector.configure(values=saved)
            key = workspace_name.get().strip()
            states = {name:ws.status(name) for name in saved}
            active = states.get(key)
            main_btn.configure(text="Pair workspace" if key not in saved else "Stop workspace" if active else "Start workspace")
            if key in saved:
                pairing_code.delete(0, "end")
                pairing.pack_forget()
            elif not pairing.winfo_manager():
                pairing.pack(fill="x", pady=(8, 0), before=pairing_anchor)
            if active and "size" in active:
                size.set(active["size"])
                tool.set(active["tool"] or "Desktop only")
            for control in (size,tool):
                control.configure(state="disabled" if active else "readonly")
            info("Ready to pair" if key not in saved else "Paired · " + ("Stopped" if not active else active["state"]))
            lines = [name+"    ·    "+(item["state"]+"   "+item.get("size","")+"   "+item.get("tool","") if item else "Stopped")
                     for name,item in states.items()]
            summary.configure(text="\n".join(lines) or "Paired desktops will appear here.")

        def tick():
            for key,proc in list(processes.items()):
                if proc.poll() is not None:
                    del processes[key]
                    if proc.returncode:
                        messagebox.showerror("Workspace stopped", f"Check Xvfb, Xfce and the enrollment for {key}.", parent=window)
            refresh()
            window.after(1500,tick)

        def selection_changed(*_):
            # Never carry a launcher selection over to another desktop.
            tool.current(0)
            size.current(1)
            refresh()

        workspace_name.trace_add("write", selection_changed)
        tick()
    if page_name:
        window.title("Desqlo " + page_name)
    if agent_only:
        ui.nav["Server"].pack_forget()
        window.unbind("<Control-Key-1>")
        stops["server"].pack_forget()
        indicators["server"].pack_forget()
    ui.show(page_name or "Server")
    poll_processes()
    try:
        window.mainloop()
    finally:
        for child, owner in reversed(list(children.values())):
            try:
                if child.poll() is None:
                    child.terminate()
                    try:
                        child.wait(timeout=6)
                    except subprocess.TimeoutExpired:
                        child.kill()
                        child.wait()
            finally:
                owner.close()


if __name__ == "__main__":
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--page", choices=("Agent", "Server"), help="Initial configuration page")
    parser.add_argument("--native-frame", action="store_true", help="Use system window controls")
    parser.add_argument("--db", type=Path, help="Issue tokens for an existing managed gateway database")
    parser.add_argument("--bin-dir", type=Path, help="Directory of trusted agent and gateway executables")
    try:
        run(parser.parse_args())
    except ImportError:
        sys.exit("Install Python Tk to use the graphical wizard.")
