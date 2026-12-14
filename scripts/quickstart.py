"""Install and run a private, loopback-only Desqlo gateway on Linux or macOS."""
import argparse
import fcntl
import getpass
import os
import signal
import stat
from pathlib import Path
import shutil
import subprocess
import tempfile
import warnings

ROOT = Path(__file__).resolve().parents[1]


def private(path):
    info = path.lstat()
    if path.is_symlink() or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise SystemExit(f"Expected a private, non-symlink path owned by you: {path}")


def control_file(role, create=False):
    folder = Path.home() / ".local/share/desqlo/quickstart"
    if create:
        folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    private(folder)
    flags = os.O_RDWR | os.O_NOFOLLOW | os.O_NONBLOCK
    fd = os.open(folder / (role + ".control"), flags | (os.O_CREAT if create else 0), 0o600)
    info = os.fstat(fd)
    if (not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or
            info.st_uid != os.getuid() or info.st_mode & 0o077):
        os.close(fd)
        raise ValueError("Unsafe local control file")
    return os.fdopen(fd, "r+b", buffering=0)


class LocalProcess:
    """The owning launcher alone signals its child. Never signal a PID from disk."""
    def __init__(self, role, paired=False):
        self.file = control_file(role, True)
        try:
            fcntl.flock(self.file, fcntl.LOCK_EX | fcntl.LOCK_NB)
            self.instance = (b"P" if paired else b"L") + os.urandom(16)
            self.file.truncate(0)
            self.file.write(self.instance)
        except BaseException:
            self.close()
            raise

    def requested(self):
        return os.pread(self.file.fileno(), 17, 17) == self.instance

    def close(self):
        self.file.close()


def local_state(role, *, stop_if=None):
    """A stale file has no exclusive lock. A late request cannot stop a new launch."""
    try:
        handle = control_file(role)
    except FileNotFoundError:
        return "Stopped"
    with handle:
        try:
            fcntl.flock(handle, fcntl.LOCK_SH | fcntl.LOCK_NB)
            return "Stopped"
        except BlockingIOError:
            data = handle.read(34)
            if len(data) < 17:
                return "Starting"
            state = "Paired" if data.startswith(b"P") else "Running"
            if state == stop_if:
                os.pwrite(handle.fileno(), data[:17], 17)
                return "Stopping"
            if data[17:] == data[:17]:
                return "Stopping"
            return state


def initialize(server, folder, prompt=None):
    db = folder / "gateway.db"
    if db.exists() or db.is_symlink():
        private(db)
        if not db.is_file():
            raise SystemExit("Invalid gateway database path.")
        return db
    print("Create the local admin password (12+ characters).")
    with warnings.catch_warnings():
        warnings.simplefilter("error", getpass.GetPassWarning)
        prompt = prompt or getpass.getpass
        message = "Password: "
        try:
            while True:
                password = prompt(message)
                if len(password) < 12 or any(c in password for c in "\r\n\0"):
                    message = "Use at least 12 characters on one line.\nPassword: "
                elif password != prompt("Confirm password: "):
                    message = "Passwords did not match. Try again.\nPassword: "
                else:
                    break
        except getpass.GetPassWarning:
            raise SystemExit("Cannot hide password input. Retry in an interactive terminal.") from None
        except (EOFError, KeyboardInterrupt):
            raise SystemExit("Setup cancelled. Run the installer again to resume.") from None
    # Publish only a successfully initialized DB. A concurrent first run cannot reset it.
    with tempfile.TemporaryDirectory(dir=folder) as temp:
        fresh = Path(temp) / "gateway.db"
        subprocess.run([server, "--db", fresh, "init-admin"], input=(password+"\n").encode(),
                       stdout=subprocess.DEVNULL, check=True)
        # Fold any remaining WAL pages into a single self-contained snapshot.
        import sqlite3
        snapshot = Path(temp) / "ready.db"
        with sqlite3.connect(fresh) as source, sqlite3.connect(snapshot) as target:
            source.backup(target)
        source.close()
        target.close()
        snapshot.chmod(0o600)
        os.link(snapshot, db)
    return db


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="check prerequisites without writing files")
    parser.add_argument("--server", type=Path, help="use an existing trusted desqlo-server executable")
    parser.add_argument("--port", type=int, default=8090)
    args = parser.parse_args()
    if os.name != "posix" or not 1024 <= args.port <= 65535:
        parser.error("Use Linux or macOS and a port between 1024 and 65535.")
    os.umask(0o077)
    folder = Path.home() / ".local/share/desqlo/quickstart"
    bundled = ROOT / "bin/desqlo-server"
    if args.server is None and bundled.is_file():
        args.server = bundled
    server = args.server.resolve() if args.server else folder / "bin/desqlo-server"
    if folder.exists() or folder.is_symlink():
        private(folder)
    db = folder / "gateway.db"
    if db.exists() or db.is_symlink():
        private(db)
    if args.server or server.exists():
        if not server.is_file() or not os.access(server, os.X_OK):
            parser.error("Provide an executable gateway with --server.")
        print("Using", server)
    else:
        if not shutil.which("cargo") or not shutil.which("cc"):
            parser.error("Install Rust and a C toolchain or use --server PATH. See README.md.")
        print("First run will build the locked gateway in", folder)
    if args.check:
        print("Database", db, "(existing)" if db.exists() else "(new)")
        return
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    private(folder)
    if not args.server and not server.exists():
        subprocess.run(["cargo", "install", "--locked", "--path", "crates/desqlo-server",
                        "--root", folder], cwd=ROOT, check=True)
    db = initialize(server, folder)
    origin = f"http://localhost:{args.port}"
    print(f"Open {origin} and sign in as admin. Register a security key. Ctrl+C stops the gateway.", flush=True)
    os.environ["DESQLO_REQUIRE_STEPUP"] = "true"
    owner = LocalProcess("server")
    try:
        child = subprocess.Popen([server, "--db", db, "serve", "--listen", f"127.0.0.1:{args.port}",
                                  "--rp-id", "localhost", "--rp-origin", origin], start_new_session=True)
        def interrupt(*_):
            raise KeyboardInterrupt
        signal.signal(signal.SIGTERM, interrupt)
        try:
            while not owner.requested():
                try:
                    raise SystemExit(child.wait(timeout=.25))
                except subprocess.TimeoutExpired:
                    continue
        except KeyboardInterrupt:
            pass
        finally:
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
    try:
        main()
    except (OSError, subprocess.CalledProcessError, getpass.GetPassWarning, EOFError) as error:
        raise SystemExit(f"Setup stopped. Use a private terminal and check prerequisites. {error}") from None
