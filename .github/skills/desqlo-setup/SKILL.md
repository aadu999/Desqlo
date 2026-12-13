---
name: desqlo-setup
description: Check prerequisites, guide a private local Desqlo gateway installation and verify first sign-in on Linux or macOS.
---

Read AGENTS.md and the local setup section in README.md. Work from the repository root.

1. Run `python3 scripts/quickstart.py --check`. For a trusted existing executable, include `--server PATH`. Report the database location and whether it exists. Never read the database, secrets or environment dump.
2. If installation is requested, use the same command without `--check` in an interactive user terminal. Leave the hidden password prompts and security key registration to the owner. Never ask for credentials in chat. Reuse existing data. Do not reset an account, change permissions, elevate privileges or install a service.
3. Verify the displayed localhost URL loads. If the port is occupied, suggest `--port 8091`. Keep the original hostname for WebAuthn. Stop the foreground server with Ctrl+C when the user requests it.
4. Report what you verified, any missing prerequisites and the exact restart command with no secrets. Remote exposure, enrollment and provider configuration are separate tasks.

For a release archive, check the workflow attestation as documented in README.md before opening it. Offer the graphical wizard for desktop setup. Keep QR codes, passwords, enrollment tokens and identity files out of transcripts and screenshots. Leave enrollment and discovery sharing to the owner. For monitor-off questions distinguish a retained display from a separate virtual session. Verify desktop build support locally with `desqlo-agent inspect` only when authorized. Do not start sharing or change lock or sleep settings during diagnosis.

The desktop wizard has Server and Agent pages. Use `--native-frame` for system controls. On desktop-enabled Linux installs, Workspaces offers separate view-only sessions. Explain that each needs its own enrollment, runs under the same OS user and may outlive the wizard. Use an independent gateway for continued remote viewing. Leave launching and stopping workspaces to the owner unless explicitly requested.
