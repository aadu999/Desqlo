"""Test real Desqlo binaries over loopback only with an ephemeral browser certificate."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
from pathlib import Path
import argparse
import hashlib
import os
import re
import secrets
import socket
import ssl
import subprocess as sp
import tempfile
import time

HOST = "desk.example.org"
IP = "127.0.0.1"


def stop(proc):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(8)
        except sp.TimeoutExpired:
            proc.kill()
            proc.wait()
            raise


def check(binary_dir, work, browser):
    server = binary_dir / "desqlo-server"
    agent = binary_dir / "desqlo-agent"
    env = {key: value for key, value in os.environ.items() if not key.startswith("DESQLO_")}
    env.update(HOME=str(work), XDG_CONFIG_HOME=str(work / ".config"), DESQLO_HOST_PROFILE="observer")
    opts = dict(cwd=work, env=env)
    with ExitStack() as ports:
        sockets = [ports.enter_context(socket.socket()) for _ in range(4)]
        for sock in sockets:
            sock.bind((IP, 0))
        public, control, local, secure = [s.getsockname()[1] for s in sockets]

    # Seed the same cache used on restart. No ACME request, public DNS or account.
    cache = work / "cache"
    cache.mkdir(mode=0o700)
    key, cert = work / "key", work / "cert"
    sp.run(["openssl", "genpkey", "-algorithm", "EC", "-pkeyopt", "ec_paramgen_curve:P-256", "-out", key], check=True, **opts)
    sp.run(["openssl", "req", "-new", "-x509", "-key", key, "-out", cert, "-days", "90",
            "-subj", "/CN="+HOST, "-addext", "subjectAltName=DNS:"+HOST], check=True, **opts)
    (cache / ("cert-"+hashlib.sha256(HOST.encode()).hexdigest())).write_bytes(key.read_bytes()+cert.read_bytes())
    tls = ssl.create_default_context(cafile=str(cert))

    def dashboard():
        with socket.create_connection((IP, public), timeout=5) as sock:
            with tls.wrap_socket(sock, server_hostname=HOST) as conn:
                conn.sendall(f"GET / HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n".encode())
                assert conn.recv(2048).startswith(b"HTTP/1.1 200 ")

    def wait_for_gateway():
        for _ in range(30):
            assert gateway.poll() is None and edge.poll() is None
            try:
                dashboard()
                return
            except OSError:
                time.sleep(.2)
        raise RuntimeError("gateway failed to connect")

    db = [server, "--db", work / "db"]
    password = secrets.token_hex(20)
    sp.run([server, "relay-init", HOST, "--ip", IP, "--port", str(control)], check=True, **opts)
    relay = [server, "relay", "--public", f"{IP}:{public}", "--bind", IP]
    sp.run([*db, "init-admin"], input=(password+"\n"+password+"\n").encode(), check=True, **opts)
    ticket = sp.check_output([*db,"add-device","--pair","Anywhere fixture"], **opts).strip()
    with ExitStack() as cleanup:
        def start(command):
            proc = sp.Popen(command, **opts)
            cleanup.callback(stop, proc)
            return proc

        edge = start(relay)
        gateway = start([*db, "serve", "--listen", f"{IP}:{local}", "--direct-https", f"{IP}:{secure}",
                         "--acme-cache", cache, "--rp-id", HOST, "--rp-origin", "https://"+HOST,
                         "--relay-file", work / "desqlo-relay/anywhere.json"])
        wait_for_gateway()
        with ThreadPoolExecutor(8) as pool:
            list(pool.map(lambda _: dashboard(), range(18)))
        stop(edge)
        assert edge.returncode == 0
        try:
            dashboard()
        except OSError:
            pass
        else:
            raise AssertionError("public path still active after shutdown")
        edge = start(relay)
        wait_for_gateway()
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
            probe.settimeout(3)
            probe.connect((IP, 3478))
            request = bytes.fromhex("000100002112a442") + secrets.token_bytes(12)
            probe.send(request)
            mapped = probe.recv(64)
            assert mapped[:4] == bytes.fromhex("0101000c") and mapped[4:20] == request[4:]
            assert (int.from_bytes(mapped[26:28], "big") ^ 0x2112) == probe.getsockname()[1]
            assert bytes(a ^ b for a, b in zip(mapped[28:], request[4:8])) == socket.inet_aton(IP)
        print("Parallel TLS requests and automatic recovery after relay restart passed", flush=True)
        if browser:
            cmd = [agent,"--config",work / "agent.json"]
            enrollment = sp.check_output([*cmd, "enroll","--server",f"http://{IP}:{local}",
                                          "--token-stdin","--name","fixture"], input=ticket, **opts)
            fp = re.search(rb"(?:[0-9a-f]{2}:){31}[0-9a-f]{2}",enrollment).group().decode()
            env["DESQLO_ICE_SERVER"] = IP
            fixture = start([*cmd, "run", "--headless"])
            script = Path(__file__).resolve().parent / "e2e/anywhere.mjs"
            viewer = sp.Popen(["node", script, HOST, str(public), cert, fp, work],
                              env={**os.environ, "DESQLO_TEST_PASSWORD": password})
            cleanup.callback(stop, viewer)
            deadline = time.monotonic() + 75
            while not (work / "connected").exists():
                assert viewer.poll() is None and time.monotonic() < deadline
                time.sleep(.2)
            stop(edge)
            assert edge.returncode == 0
            edge = start(relay)
            wait_for_gateway()
            (work / "restored").touch()
            assert viewer.wait(timeout=60) == 0
            stop(fixture)
        stop(gateway)
        assert gateway.returncode == 0


if __name__ == "__main__":
    args = argparse.ArgumentParser()
    args.add_argument("bin", type=Path)
    args.add_argument("--browser", action="store_true")
    config = args.parse_args()
    os.umask(0o077)
    with tempfile.TemporaryDirectory() as root:
        check(config.bin.resolve(), Path(root), config.browser)
