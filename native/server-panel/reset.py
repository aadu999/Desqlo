"""Offline password rotation for RC1. Called with an exclusive launcher lock."""
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path

server, path = map(Path, sys.argv[1:])
password = sys.stdin.buffer.read()
if len(password.decode()) < 12 or any(c in password for c in b"\r\n\0"):
    raise SystemExit(1)
# Use the installed gateway's Argon2 policy. Never expose the new password in argv.
with tempfile.TemporaryDirectory(dir=path.parent) as tmp:
    fresh = Path(tmp) / "hash.db"
    subprocess.run([server, "--db", fresh, "init-admin"], input=password + b"\n",
                   stdout=subprocess.DEVNULL, check=True)
    with sqlite3.connect(fresh) as source:
        digest, = source.execute("SELECT password_hash FROM admin_users").fetchone()
    source.close()
with sqlite3.connect(path.as_uri() + "?mode=rw", uri=True) as db:
    db.execute("BEGIN IMMEDIATE")
    if db.execute("UPDATE admin_users SET password_hash=?", (digest,)).rowcount != 1:
        raise SystemExit(1)
    db.execute("DELETE FROM sessions")
db.close()
