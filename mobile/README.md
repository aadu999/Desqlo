# Desqlo mobile preview

SwiftUI for iOS 16+ and Jetpack Compose for Android 8+. Both use the same Rust client through UniFFI. The independent Cargo workspace keeps mobile code out of the production server and agent builds.

## Try it offline

Tap **Explore offline demo** to use sample computers without a gateway or password. Search by name, hostname or operating system. Filter by availability and open a device to see its identity and reported capabilities. A quarantined device is always shown separately, even if the host reported it online. Exit the demo to return to sign-in.

## Connect a test gateway

Use a synthetic owner account on a test deployment. Enter a trusted HTTPS origin such as `https://desk.example.com` or `https://desk.example.com:9443`. Sign in with a username and password. Refresh to see the latest online, offline and quarantined machines. A refresh failure clears the list and requires signing in again.

| Deployment | What the phone needs |
| --- | --- |
| AWS public endpoint | DNS and a TLS reverse proxy forwarding the Desqlo API at the origin root |
| Private VPC | Private DNS and a route through an authorized VPN or equivalent private connection |
| Home PC or personal server | LAN or VPN reachability and a matching trusted certificate. A reachable HTTPS tunnel also works if it passes the API through without redirects. |

The client uses Rustls with WebPKI roots. Use a public CA certificate for a domain you control, including with split DNS. Installing a private root on the phone alone will not enable it here. There is no certificate bypass, browser login redirect flow, automatic network traversal or gateway discovery.

The dashboard action opens the gateway in your default browser. The browser uses its own session and may ask you to sign in, pair or unlock. The app does not transfer its session, password, or device information in the link. The offline demo has no dashboard handoff.

## Security boundary

**The UI shows inventory only. The gateway issues a normal owner session.** A compromised app process could use that authority elsewhere. Only use a trusted gateway with synthetic data until scoped authentication is available. The gateway receives your password and supplies the inventory. The app does not independently confirm device identity or enforce a time window for device access. There is no desktop, terminal, file transfer, passkey or agent control in this preview.

The SDK holds the session cookie in memory. Sign-out and backgrounding (Android activity stop or iOS background) discard the local view and queue logout behind any pending request. The OS may suspend or kill the app or connectivity may fail before server revocation. An orphaned session can remain valid until server expiry or revocation. Android rotation can also sign you out.

## Verify the shared code

From the repository root with stable Rust, Python 3, curl and the Desqlo build prerequisites installed, run

```sh
cargo test --locked --manifest-path mobile/core/Cargo.toml
mobile/bindings.sh
mobile/test-gateway.sh
```

The final script runs the otherwise ignored test against a temporary loopback gateway using synthetic credentials and an offline fixture. It checks failed login, inventory and server-side rejection of a logged-out cookie. This test bypasses TLS only inside the Rust test module. Generated sources and libraries stay under ignored directories.

## Android

Use JDK 17, Gradle 8.9, Android SDK 35 and the NDK. Set ANDROID_HOME and ANDROID_NDK_HOME to their installed directories.

```sh
rustup target add aarch64-linux-android x86_64-linux-android
cargo install cargo-ndk --locked
mobile/android/build-native.sh
gradle -p mobile/android :app:assembleDebug
```

Open `mobile/android` in Android Studio to run on ARM64 hardware or an x86_64 emulator.

## iOS

On a Mac with Xcode and XcodeGen installed, run

```sh
sim=aarch64-apple-ios-sim
if [ "$(uname -m)" = x86_64 ]; then sim=x86_64-apple-ios; fi
rustup target add aarch64-apple-ios "$sim"
mobile/ios/build-native.sh
open mobile/ios/Desqlo.xcodeproj
```

Select a simulator matching the Mac CPU. Use the launch argument `--demo` to start with the offline sample list. For physical hardware configure a development team and a unique bundle identifier in the generated project. Regenerate after changes to the SDK or project spec.

## Test builds and screen checks

The [mobile workflow](../.github/workflows/mobile.yml) produces an Android debug APK and an unsigned Intel iOS Simulator application. Neither artifact is a store release. The simulator application cannot be installed directly on an iPhone. For repeatable review use the [screen contracts](screens.json) and a clean test profile.

On a small phone the main decision is which computer to inspect. A searchable list keeps more names visible than a grid of status cards. Device details get their own view so long IDs can wrap. Use the larger display for additional context where space permits. If text scales up, keep warnings and actions readable and allow vertical scrolling. Confirm with VoiceOver and TalkBack before distributing to end users.

## Parallel follow-up work

Start from the integrated GitHub revision in separate worktrees per [engineering workflow](../docs/parallel-engineering.md).

- Gateway owner — issue short-lived, revocable inventory-only sessions. Test denial of all writes except logout, device relay connections and privilege upgrades. Require explicit scope negotiation and fail closed on older gateways.
- Android owner — compile and run the debug build, verify JNA on both ABIs, background during login and refresh, and confirm a late response never restores a discarded session.
- iOS owner — verify device and simulator linking, multitasking privacy and suspension during logout. Test on a real device before distribution.
- Security owner — test invalid certificates, expiry, quarantine transitions, malformed inventory and private routing with synthetic fixtures. Require independent host authorization and time-limited grants before adding control.
