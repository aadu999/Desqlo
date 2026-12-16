"""Run with the path to a built desqlo-server. Never use a live identity or tunnel."""
import os
import socket
import sqlite3
import subprocess as sp
import sys
import tempfile
from pathlib import Path

os.umask(0o077)
with tempfile.TemporaryDirectory() as base:
    home = Path(base)
    folder = home / ".local/share/desqlo/quickstart"
    folder.mkdir(parents=True)
    bin_dir = home / "bin"
    bin_dir.mkdir()
    server = bin_dir / "desqlo-server"
    server.symlink_to(Path(sys.argv[1]).resolve())
    stub = bin_dir / "cloudflared"
    stub.write_text('#!/bin/sh\necho "| https://fixture.trycloudflare.com |" >&2\necho "Registered tunnel connection" >&2\nexec sleep 130\n')
    stub.chmod(0o700)
    tail = bin_dir / "tailscale"
    tail.write_text("""#!/bin/sh
case "$*" in
    'status --json') echo '{"BackendState":"Running","Self":{"DNSName":"desk.lab.ts.net."},"Peer":{"a":{"Online":true,"DNSName":"peer.lab.ts.net."}}}' ;;
    'serve status --json') if [ -e "$HOME/busy" ]; then echo '{"TCP":{"443":{}}}'; else echo '{}'; fi ;;
    'serve --https=443 http://127.0.0.1:'*) echo 'Available within your tailnet:'; echo 'https://desk.lab.ts.net/'; exec sleep 130 ;;
    *) exit 10 ;;
esac
""")
    tail.chmod(0o700)
    creds = home / ".cloudflared"
    creds.mkdir()
    (creds / "de11aaaa-5555-4444-aaaa-bbbbbbbbbbbb.json").write_text("{}")
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        (folder / "ubuntu-pair").write_text(f"{sock.getsockname()[1]}\nfixture\n")
    env = dict(HOME=base, PATH=str(bin_dir) + os.pathsep + os.environ["PATH"], DESQLO_PANEL_FIXTURE="isolated")
    db = folder / "gateway.db"
    sp.run([server, "--db", db, "init-admin"], input=b"synthetic-first-admin\n", env=env, check=True)
    with sqlite3.connect(db) as conn:
        original = conn.execute("SELECT id,password_hash FROM admin_users").fetchone()
        conn.execute("INSERT INTO sessions (id,user_id,created_at,expires_at) VALUES ('test',?,1,9999999999)", (original[0],))
    conn.close()
    for key in ("CARGO_HOME", "RUSTUP_HOME"):
        env[key] = os.environ[key]
    if os.environ.get("CARGO_TARGET_DIR"):
        env["CARGO_TARGET_DIR"] = os.environ["CARGO_TARGET_DIR"]
    sp.run(["cargo","test","--locked","--manifest-path",Path(__file__).with_name("Cargo.toml"),"--","--include-ignored"],env=env,check=True,timeout=180)
    with sqlite3.connect(db) as conn:
        current = conn.execute("SELECT id,password_hash FROM admin_users").fetchone()
        assert current[0] == original[0] and current[1] != original[1]
        assert conn.execute("SELECT count(*) FROM sessions").fetchone()[0] == 0
