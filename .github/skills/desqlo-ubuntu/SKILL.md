---
name: desqlo-ubuntu
description: Install Desqlo from a reviewed checkout on Ubuntu 22.04 or newer, configure a personal loopback gateway, pair this computer and verify its observer without exposing credentials.
---

Read AGENTS.md and docs/ubuntu.md. Use the signed-in user's shell at the reviewed repository root. Record the commit. Run `python3 scripts/ubuntu_setup.py --check`. Stop on an existing unrelated identity, unexpected gateway, or occupied port. Never reset, force enrollment or read credential files.

On Ubuntu 22.04 the desktop requires an Xorg login. Do not attempt XWayland capture. For an authorized first install run `./scripts/ubuntu_install.sh --generate-password` in a persistent terminal. Add `--headless` on a server or when sharing the desktop was not requested. Only APT uses sudo. Leave any authentication prompt to the owner. A verified matching binary directory can skip compilation with `python3 scripts/ubuntu_setup.py --install --bin-dir PATH --generate-password`. For an existing managed pair restart with `python3 scripts/ubuntu_setup.py` and the same port and desktop mode.

Wait for “Observer started”, verify the localhost sign-in page and keep the supervisor alive. Report the URL, public fingerprint, private first-login file location, restart and stop commands. Leave password retrieval, passkey enrollment and browser fingerprint confirmation to the owner. No remote exposure, operator grant, or service installation is implied.
