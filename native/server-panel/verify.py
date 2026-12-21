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
    # Intercept certificate requests unconditionally. The real server only ever
    # handles loopback operations during the fixture, with no ACME arguments.
    (bin_dir / "local-server").symlink_to(Path(sys.argv[1]).resolve())
    server.write_text(r'''#!/bin/sh
set -eu
case " $* " in
  *" --relay-file "*)
    test "$3" = serve
    test "$4" = --relay-file && test -f "$5" || exit 2
    test "$6" = --direct-https
    case "$7" in 127.0.0.1:*) ;; *) exit 2;; esac
    test "$8" = --acme-cache
    test "${10}" = --listen
    test "${12}" = --rp-id && test "${13}" = desk.example.org || exit 2
    test "${14}" = --rp-origin && test "${15}" = https://desk.example.org || exit 2
    if test -f "$HOME/relay-fail"; then exit 2; fi
    if test -f "$HOME/relay-offline"; then echo "desqlo-relay reconnecting"; else echo "desqlo-relay connected"; fi
    echo "desqlo-https certificate-loaded"
    echo "desqlo-server listening on ${11}"
    exec sleep 130
    ;;
  *" --direct-https "*|*" --acme-cache "*)
    test "$3" = serve
    test "$4" = --direct-https && test "$5" = "0.0.0.0:$FIXTURE_TLS_PORT" || exit 2
    test "$6" = --acme-cache && test "$7" = "$HOME/.local/share/desqlo/quickstart/acme" || exit 2
    test -d "$7"
    test "$8" = --listen
    test "${10}" = --rp-id && test "${11}" = desk.example.org || exit 2
    test "${12}" = --rp-origin && test "${13}" = https://desk.example.org || exit 2
    touch "$HOME/direct-start"
    if test -f "$HOME/cache-error"; then echo "desqlo-https cache-error"; fi
    echo "desqlo-https certificate-loaded"
    echo "desqlo-server listening on $9"
    exec sleep 130
    ;;
  *) exec "$HOME/bin/local-server" "$@" ;;
esac
''')
    server.chmod(0o700)
    # Never start a capture backend in this fixture.
    agent = bin_dir / "desqlo-agent"
    agent.write_text(r'''#!/bin/sh
set -eu
test "$1" = --config
case "$3" in
  enroll)
    test "$4" = --server
    test "$6" = --token-stdin
    case "$(cat)" in DESQLO_ENROLL_*) ;; *) exit 1 ;; esac
    printf '{"server_url":"%s"}' "$5" >"$2"
    ;;
  fingerprint) test -f "$2"; echo "fixture" ;;
  run)
    if [ "$DESQLO_HOST_PROFILE" = paired-mfa ]; then
        test "$DESQLO_DISCOVER_AGENTS" = encrypted
        test "$DESQLO_AGENT_ALLOW" = codex
        test "$DESQLO_AGENT_WORKSPACE" = "$HOME"
        test "$DESQLO_OPERATOR_KEY_FILE" = "$HOME/.local/share/desqlo/operator/browser.json"
        touch "$HOME/paired"
        exec sleep 130
    fi
    test "$DESQLO_HOST_PROFILE" = observer
    test "$DESQLO_DISCOVER_AGENTS" = 0
    test -z "${DESQLO_OPERATOR_KEY_FILE-}"
    touch "$HOME/observer"
    exec sleep 130
    ;;
  *) exit 1 ;;
esac
''')
    agent.chmod(0o700)
    stub = bin_dir / "cloudflared"
    stub.write_text('#!/bin/sh\necho "| https://fixture.trycloudflare.com |" >&2\necho "Registered tunnel connection" >&2\nexec sleep 130\n')
    stub.chmod(0o700)
    creds = home / ".cloudflared"
    creds.mkdir()
    (creds / "de11aaaa-5555-4444-aaaa-bbbbbbbbbbbb.json").write_text("{}")
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        (folder / "ubuntu-pair").write_text(f"{sock.getsockname()[1]}\nfixture\n")
    env = dict(HOME=base, PATH=str(bin_dir) + os.pathsep + os.environ["PATH"], DESQLO_PANEL_FIXTURE="isolated")
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        env["FIXTURE_TLS_PORT"] = str(sock.getsockname()[1])
    db = folder / "gateway.db"
    sp.run([server, "--db", db, "init-admin"], input=b"synthetic-first-admin\n", env=env, check=True)
    with sqlite3.connect(db) as conn:
        original = conn.execute("SELECT id,password_hash FROM admin_users").fetchone()
        conn.execute("INSERT INTO sessions (id,user_id,created_at,expires_at) VALUES ('test',?,1,9999999999)", (original[0],))
    conn.close()
    for key in ("CARGO_HOME", "RUSTUP_HOME"):
        env[key] = os.environ[key]
    for key in ("CARGO_TARGET_DIR", "CARGO_PROFILE_DEV_DEBUG"):
        if key in os.environ:
            env[key] = os.environ[key]
    sp.run(["cargo","test","--locked","--manifest-path",Path(__file__).with_name("Cargo.toml"),"--","--include-ignored"],env=env,check=True,timeout=180)
    with sqlite3.connect(db) as conn:
        current = conn.execute("SELECT id,password_hash FROM admin_users").fetchone()
        assert current[0] == original[0] and current[1] != original[1]
        assert conn.execute("SELECT count(*) FROM sessions").fetchone()[0] == 0
