# Native Server panel

Rust supervises the Rust gateway and Cloudflare connector. The local widgets use AppKit on macOS and GTK 3 on Linux. The panel has no web management endpoint. Python runs on demand for the RC1-compatible offline password reset and advanced setup. The Agent has its own independent launcher.

## Build

Use Rust 1.90 or later, a C toolchain and the system UI SDK. Run from the repository root.

```sh
# macOS with Xcode command line tools
rustup target add aarch64-apple-darwin x86_64-apple-darwin
native/server-panel/build.sh

# Ubuntu with libgtk-3-dev, pkg-config and build-essential
ARCHS="$(uname -m)" native/server-panel/build.sh
```

The output directory is `target/panel`. Each prebuilt artifact is named for its Rust target. For Linux ARM64 use a native host or install the target Rust standard library, cross GCC, libc headers and target GTK 3 runtime. The Linux binaries require glibc 2.34 or later. The toolchain signs Mac panel executables locally. The installer checks SHA-256 before staging and ad-hoc signing only the Server app.

## Verification

```sh
python3 native/server-panel/verify.py /absolute/path/to/desqlo-server
```

This builds Rust tests and uses a temporary home, synthetic password and session, an isolated loopback port and a stub cloudflared. It checks password rotation, sign-out, rejection of invalid hosts, open stream shutdown, pause, resume and both restart paths. Check the platform widgets separately on the matching desktop. Run the repository integration gates before publishing the four platform binaries and SHA256SUMS. Update the installer pins only for an immutable release.

## Ownership and pairing

The panel checks the per-user quickstart database and launcher lock. It signals only its own children. A gateway launched by a different supervisor must be managed there. The loopback route closes established streams and rejects new connections while Quick sharing is paused. The connector stays alive. Restarting a named connector uses a generated single-host ingress and the owner’s existing private credential file. An unexpected connector exit can invalidate a Quick URL. Never copy a browser key or MFA seed to another origin.

Reset requires the server stopped. The installed gateway hashes the new password in a temporary private database. A transaction updates the existing sole owner and invalidates all sessions without modifying passkeys or device records. Keep filesystem access restricted to the owning account.
