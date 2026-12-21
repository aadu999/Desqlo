---
name: desqlo-install
description: Install, join or upgrade a self-hosted Desqlo desktop or headless agent on macOS or supported Linux using verified prebuilt packages. Use for Desqlo setup and pairing requests.
---

# Configure Desqlo

1. Identify the OS, CPU, desktop session and existing installation using metadata only. Confirm the user's intended role if ambiguous. Ubuntu 22.04 desktop needs x86-64 and Xorg. Ubuntu 24.04 supports x86-64 and ARM64. Check https://desqlo.pages.dev/docs/#install for other targets. Stop on an unsupported platform, conflicting identity or occupied port for a new gateway.
2. For an authorized install, download https://desqlo.pages.dev/install.sh into a private temporary directory with curl -fsSL. Check the script against SHA-256 d2670de9772b8264f89f6d0c4ce15bfe220177bf731286ea8ca199f1b9668d3d using shasum -a 256 or sha256sum. Stop on mismatch. Run sh on the checked file in the owner's interactive terminal as a regular user. The script verifies the release archive. Only Linux package management needs sudo.
3. For viewing only, open the existing dashboard without installing anything. Choose 1 to host a new dashboard. Select local access by default. For requested private Tailscale sharing, confirm the CLI is signed in and choose 4 in the access menu. Leave the final sharing confirmation to the owner. Choose 2 for Agent only on an existing gateway. Use 3 or 4 for the corresponding headless roles and keep that terminal open. Choose 5 for desktop upgrades. Preserve existing processes, URLs, database, operator records and device identity. Never force enrollment or reset passwords.
4. Hand private prompts to the owner locally. Keep passwords, enrollment tokens, QR codes, authenticator codes and keys out of chat, logs and screenshots. For a new desktop gateway let the installer enroll this computer. To join, have the owner issue a one-use code under Server → Gateway with sharing stopped, then use Agent → Enroll with the verified HTTPS origin.
5. Verify installed apps and enrollment status. For a new local gateway check http://localhost:8090 when running. Let the owner compare the device fingerprint before trust. Keep access view-only. Start desktop sharing, expose a tunnel, enable MFA control or allow tools only when separately requested. Never stop an existing Quick Tunnel to test an upgrade.
6. Report verified results, pending owner steps, how to open and stop the apps, and any blockers. Distinguish installed files from running versions. For headless sessions Ctrl+C stops the foreground process.
