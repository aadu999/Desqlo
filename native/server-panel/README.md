# Desqlo desktop

One Rust controller implements the Server and Agent roles. AppKit and GTK 3 render the controls defined in forms.h. The installer selects the role through the Mac bundle name or Linux executable name. No local management port is exposed. Use a private test HOME for all checks.

Run from the repository with a current stable Rust toolchain. Install the Apple SDK or Linux GCC, pkg-config and libgtk-3-dev. Set TARGETS to the desired Rust triples, separated by spaces. On Linux cross compilation also requires matching GCC and libraries.

```sh
cargo fmt --manifest-path native/server-panel/Cargo.toml --check
cargo test --locked --manifest-path native/server-panel/Cargo.toml
native/server-panel/build.sh
cargo build --locked -p desqlo-server
CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" python3 native/server-panel/verify.py target/debug/desqlo-server
```

The last command is an engineering fixture. It uses a temporary database, a simulated connector and an isolated loopback port. Neither application ships a Python runtime or script.

Use packaging/native/bundle.sh with an engine directory, platform ID and output directory. Check the new archives before updating the SHA-256 pins in site/install.sh. See [the installation guide](../../docs/guided-install.md).
