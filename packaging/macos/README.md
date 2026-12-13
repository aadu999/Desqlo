# Temporary Mac viewer

From a trusted checkout on the Mac, run `bash packaging/macos/Desqlo-Trial.command` in Terminal. No sudo, Homebrew, existing Desqlo installation or Cloudflare account is required. This is a trial script for Intel and Apple Silicon. Native validation is pending.

The script asks for local consent and a new password. It checks pinned SHA-256 hashes for Desqlo v0.3.0 and cloudflared 2026.12.0, creates a disposable database, and opens a public HTTPS sign-in page through a Cloudflare Quick Tunnel. Use a unique password and keep it separate from the URL. The URL is public and Cloudflare terminates TLS. Avoid sensitive desktop content.

Open the printed link on another device, sign in as **admin**, select **Mac**, and compare the fingerprint with Terminal. The observer profile permits viewing the desktop and semantic observations. Remote input, shell and files are disabled. Grant Screen Recording to Terminal in System Settings → Privacy & Security if needed. macOS may require restarting Terminal and repeating the trial. A new trial creates a new URL and fingerprint. Keep Gatekeeper enabled.

Press Control+C to stop. The foreground script also stops after about 30 minutes. On normal exit it removes its temporary binaries, credentials, logs and device configuration. No service is installed. A force quit or power loss may leave temporary files behind. If a session ends unexpectedly, check that the trial processes have exited before starting again.
