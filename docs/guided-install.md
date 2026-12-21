# Install and upgrade Desqlo

Run as the desktop user. [Review the installer](../site/install.sh) or [see the illustrated handbook](https://desqlo.pages.dev/docs/).

```sh
curl -fsSL https://raw.githubusercontent.com/aadu999/Desqlo/main/site/install.sh | sh
```

The installer selects a prebuilt release and checks its SHA-256 before extraction. The desktop uses native AppKit on Intel and Apple silicon Macs and GTK 3 on Linux. Ubuntu 22.04 x86-64 requires Xorg. Ubuntu 24.04 supports x86-64 and ARM64, including Wayland with portal consent. Debian 12+ x86-64 and Raspberry Pi OS headless builds are experimental. Linux desktop installation uses sudo for APT packages.

## Choose the computer’s role

If you only want to connect, open the existing dashboard address in a browser. You need no Desqlo installation on the viewing computer.

See the [integrated Server walkthrough](one-computer.md) for development builds. The published 0.5.0 archives still use two desktop launchers.

## Choose one mode

| Choice | What happens |
| --- | --- |
| 1 | Install Server with its host (separate Agent on 0.5.0). Choose local access, Quick Tunnel, a named tunnel or Direct HTTPS on integrated builds. Enter a device name and confirm an admin password of at least 12 characters. The installer pairs this computer locally. |
| 2 | Install Agent only. On the original Server stop screen sharing and use Gateway to issue a one-time code. On the new computer open Enroll and enter the exact trusted gateway and code. |
| 3 | Start a headless gateway and observer on loopback. Keep this terminal open. Ctrl+C stops the pair. |
| 4 | Join an HTTPS gateway as a headless observer with a one-time code. |
| 5 | Upgrade installed desktop apps without re-enrolling, restarting services or opening a tunnel. Old program files go under `~/.local/share/desqlo/backups`. |

## Stop, restart and password reset

Open Server from Applications or the Linux app menu. Start the gateway and open the dashboard. For [Anywhere](anywhere.md), choose **5** in the second menu on compatible builds. Import the private file once in Server and confirm sharing. Option 5 in the first menu remains the desktop upgrade. For [Direct HTTPS](direct-https.md), choose **4** in the desktop access menu on a compatible build and confirm in Server. For a tunnel, confirm **Start tunnel** under Cloudflare. For local sharing use **This computer → Share view only** (in 0.5.0 use **Agent → View only**). Compare the fingerprint before trusting the device. Stop sharing before pairing a browser. Paste the public browser code into **Browser MFA**, compare the groups, scan the private QR locally, verify the digits and choose **Start with MFA**. Unlock using a fresh code in the paired browser.

**Stop agent** disconnects the desktop. **Stop server** stops the personal gateway. Use **Account → Reset admin password** while stopped. Reset signs out browsers and retains the device identity and browser MFA record. It does not reset an independently managed system service.

Quick Tunnel URLs last only for the lifetime of their cloudflared process. **Stop tunnel** pauses Quick forwarding, **Restart tunnel** resumes under the same connector, and **End test** or quitting Server releases the URL. Keep an existing supervisor running during upgrade. A new Server window cannot adopt a different process. For persistence across exits use a named tunnel with existing DNS and private credentials under `~/.cloudflared/<uuid>.json`.

When making an offline backup, stop the services and save the complete quickstart directory (including SQLite sidecars), the operator directory and the Agent config. Never publish those files. Mac builds are ad-hoc signed. Review Screen Recording and Accessibility for the new Agent identity if prompted.
