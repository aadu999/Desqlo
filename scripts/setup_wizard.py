"""Legacy pairing format fixtures for interoperability tests."""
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
