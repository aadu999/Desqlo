"""Install and run a private, loopback-only Desqlo gateway on Linux or macOS."""
import argparse
import getpass
import os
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
        password = prompt("Password: ")
        if len(password) < 12 or any(c in password for c in "\r\n\0"):
            raise SystemExit("Use at least 12 characters on one line.")
        if password != prompt("Confirm password: "):
            raise SystemExit("Passwords did not match.")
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
    os.execv(server, [server, "--db", db, "serve", "--listen", f"127.0.0.1:{args.port}",
                      "--rp-id", "localhost", "--rp-origin", origin])


if __name__ == "__main__":
    try:
        main()
    except (OSError, subprocess.CalledProcessError, getpass.GetPassWarning, EOFError) as error:
        raise SystemExit(f"Setup stopped. Use a private terminal and check prerequisites. {error}") from None
