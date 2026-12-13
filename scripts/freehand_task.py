#!/usr/bin/env python3
"""Run one reviewed task in a separately isolated agent VM. No gateway access needed."""
import argparse
import json
import os
import shlex
import shutil
import tempfile
from pathlib import Path
import subprocess
import sys
from uuid import UUID


def profile_path():
    return Path.home() / ".config" / "desqlo-freehand" / "profile.json"


def validate(executable, workspace):
    exe, root = Path(executable), Path(workspace)
    if not str(exe).isprintable() or not str(root).isprintable():
        raise ValueError("Choose paths without control characters.")
    if not exe.is_absolute() or not exe.is_file() or not os.access(exe, os.X_OK):
        raise ValueError("Choose an executable FreeHand file using an absolute path.")
    if not root.is_absolute() or not root.is_dir() or not os.access(root, os.R_OK | os.X_OK):
        raise ValueError("Choose an accessible project folder using an absolute path.")
    # Preserve the launcher name for symlinked multicall executables.
    return exe, root.resolve(strict=True)


def private(path):
    info = path.lstat()
    if path.is_symlink() or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise ValueError(f"Expected a private, non-symlink path owned by you at {path}")


def save_profile(executable, workspace):
    exe, root = validate(executable, workspace)
    path = profile_path()
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    private(path.parent)
    with tempfile.NamedTemporaryFile(dir=path.parent, mode="w", delete=False) as tmp:
        try:
            json.dump({"executable": str(exe), "workspace": str(root)}, tmp)
            tmp.flush()
            os.fsync(tmp.fileno())
            os.replace(tmp.name, path)
        finally:
            Path(tmp.name).unlink(missing_ok=True)


def read_profile():
    path = profile_path()
    private(path.parent)
    private(path)
    if not path.is_file() or path.stat().st_size > 16384:
        raise ValueError("Invalid FreeHand profile.")
    data = json.loads(path.read_bytes())
    if not isinstance(data, dict) or not all(isinstance(data.get(k), str) for k in ("executable", "workspace")):
        raise ValueError("Invalid FreeHand profile.")
    return data["executable"], data["workspace"]


def setup(parent=None):
    import tkinter as tk
    from tkinter import filedialog, messagebox, ttk
    import webbrowser

    win = tk.Toplevel(parent) if parent else tk.Tk()
    win.title("Set up FreeHand")
    if parent:
        win.transient(parent)
    frame = ttk.Frame(win, padding=24)
    frame.pack(fill="both", expand=True)
    frame.columnconfigure(0, weight=1)

    def note(text, line):
        ttk.Label(frame, text=text, wraplength=500, justify="left").grid(
            row=line, column=0, columnspan=2, sticky="ew", pady=(8, 5))

    ttk.Label(frame, text="Microsoft FreeHand", font=("DejaVu Sans", -21, "bold")).grid(
        row=0, column=0, sticky="w")
    ttk.Button(frame, text="Install guide", command=lambda: webbrowser.open(
        "https://github.com/microsoft/FreeHand")).grid(row=0, column=1)
    note("Install FreeHand and configure its model provider in a disposable VM. "
         "FreeHand can execute commands. Keep the gateway and delegate credentials outside this VM.", 1)
    exe, root, status = (tk.StringVar(win) for _ in range(3))

    def picker(title, var, line, browse):
        note(title, line)
        ttk.Entry(frame, textvariable=var, width=48).grid(row=line+1, column=0, sticky="ew", padx=(0, 8))

        def choose():
            selected = browse(parent=win, title=title)
            if selected:
                var.set(selected)

        ttk.Button(frame, text="Browse", command=choose).grid(row=line+1, column=1, sticky="ew")

    picker("FreeHand executable", exe, 2, filedialog.askopenfilename)
    picker("Project folder inside the VM", root, 4, filedialog.askdirectory)
    controls = ttk.Frame(frame)
    controls.grid(row=6, column=0, columnspan=2, sticky="w", pady=(16, 6))
    ttk.Label(frame, textvariable=status, wraplength=500).grid(row=7, column=0, columnspan=2, sticky="w")

    def detect():
        dirs = [p for p in os.get_exec_path() if os.path.isabs(p)]
        dirs.append(str(Path.home() / ".local/bin"))
        found = shutil.which("freehand", path=os.pathsep.join(dirs))
        if found:
            exe.set(str(Path(found).absolute()))
        status.set("Found a launcher. Verify its path before saving." if found else
                   "No launcher on PATH. Browse to the executable or open the install guide.")

    def save():
        try:
            save_profile(exe.get(), root.get())
            status.set("Saved locally. No program was run. Provider access and VM isolation are unverified.")
        except (OSError, ValueError) as exc:
            messagebox.showerror("Cannot save FreeHand", str(exc), parent=win)

    def clear():
        try:
            if profile_path().parent.exists():
                private(profile_path().parent)
                profile_path().unlink(missing_ok=True)
            exe.set("")
            root.set("")
            status.set("Local settings removed. Project files and provider settings are unchanged.")
        except (OSError, ValueError) as exc:
            messagebox.showerror("Cannot remove settings", str(exc), parent=win)

    for title, callback in (("Detect FreeHand", detect), ("Save settings", save), ("Forget settings", clear)):
        style = "Primary.TButton" if parent and callback == save else "TButton"
        ttk.Button(controls, text=title, command=callback, style=style).pack(side="left", padx=(0, 8))
    note("To review a claimed task, run this in the VM terminal with your bundle path. "
         "Check the request and enter the task ID to approve.", 8)
    def command(bundle):
        return shlex.join(["python3", str(Path(__file__).resolve()), "--configured", bundle])

    cmd = tk.StringVar(win, command("/inbox/task.json"))

    def select_bundle():
        bundle = filedialog.askopenfilename(parent=win, title="Claimed task", filetypes=[("JSON", "*.json")])
        if bundle:
            if not bundle.isprintable():
                messagebox.showerror("Invalid path", "Choose a path without control characters.", parent=win)
                return
            cmd.set(command(bundle))

    def copy_command():
        win.clipboard_clear()
        win.clipboard_append(cmd.get())
        status.set("Review command copied. Check the saved settings before running it.")

    review = ttk.Frame(frame)
    review.grid(row=10, column=0, sticky="w", pady=(16, 0))
    ttk.Button(review, text="Choose task", command=select_bundle).pack(side="left")
    ttk.Button(review, text="Copy command", command=copy_command).pack(side="left", padx=8)
    ttk.Entry(frame, textvariable=cmd, state="readonly").grid(row=9, column=0, columnspan=2, sticky="ew")
    ttk.Button(frame, text="Done", command=win.destroy).grid(row=10, column=1, sticky="e", pady=(16, 0))
    for var in (exe, root):
        var.trace_add("write", lambda *_: status.set("Unsaved changes"))
    try:
        saved_exe, saved_root = read_profile()
        exe.set(saved_exe)
        root.set(saved_root)
        validate(saved_exe, saved_root)
        status.set("Saved paths available. No program was run.")
    except FileNotFoundError:
        detect()
    except (ValueError, OSError) as exc:
        status.set(str(exc))
    if parent:
        win.grab_set()
    else:
        win.mainloop()


def prompt(item):
    if item.get("status") != "running" or not all(
        isinstance(item.get(k), str) and item[k].strip() for k in ("title", "instructions")
    ):
        raise ValueError("Expected a claimed task")
    return "Task: " + item["title"] + "\n\n" + item["instructions"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path, nargs="?")
    targets = parser.add_mutually_exclusive_group(required=True)
    targets.add_argument("--setup", action="store_true", help="Configure FreeHand locally")
    targets.add_argument("--configured", action="store_true", help="Use saved FreeHand settings")
    for tool in ("freehand", "codex", "opencode"):
        targets.add_argument("--" + tool, type=Path, help="Absolute local executable")
    targets.add_argument("--antigravity-export", type=Path, help="New JSON handoff file for manual IDE review")
    args = parser.parse_args()
    if args.setup:
        if args.bundle:
            parser.error("Setup does not accept tasks")
        setup()
        return 0
    if not args.bundle:
        parser.error("Select a claimed task bundle")
    options = {}
    if args.configured:
        try:
            args.freehand, workspace = validate(*read_profile())
        except (ValueError, OSError) as exc:
            parser.error(f"Check FreeHand settings with --setup. {exc}")
        print("Project folder", ascii(str(workspace)), file=sys.stderr)
        options["cwd"] = workspace
    target = args.freehand or args.codex or args.opencode or args.antigravity_export
    if not target.is_absolute():
        parser.error("Use an absolute path")
    with args.bundle.open("rb") as file:
        raw = file.read(65537)
    if len(raw) > 65536:
        parser.error("Oversized task")
    item = json.loads(raw)
    task_id = str(UUID(item["id"]))
    text = prompt(item)
    print("Review this untrusted request in a disposable VM. Agents may execute commands.",
          json.dumps(item, indent=2, ensure_ascii=True), sep="\n", file=sys.stderr)
    print("Local target", ascii(str(target)), file=sys.stderr)
    print("Type the full task ID to continue:", file=sys.stderr, flush=True)
    if not sys.stdin.isatty() or sys.stdin.readline().strip() != task_id:
        sys.exit("Cancelled")
    # Only the local operator selects the executable and working directory.
    if args.antigravity_export:
        with os.fdopen(os.open(target, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "w") as output:
            json.dump({"id": task_id, "untrusted_request": text}, output, indent=2)
        return 0
    if args.codex:
        return subprocess.run([str(target), "exec", "--sandbox", "read-only", "-"],
                              input=text.encode("utf-8")).returncode
    flags = ["run", "--agent", "plan"] if args.opencode else ["-p"]
    return subprocess.run([str(target), *flags, text], stdin=subprocess.DEVNULL, **options).returncode


if __name__ == "__main__":
    sys.exit(main())
