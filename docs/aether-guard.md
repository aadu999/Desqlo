# Aether Guard operator guide

## Upgrade behavior

The agent reads `DESQLO_HOST_PROFILE` from its local process environment at startup. Restart the agent to apply a change. Existing deployments without this setting become observers. Unknown values stop startup. Service managers must set the environment on the service itself.

| Host setting | Scope of every connected session |
| --- | --- |
| `observer` (default) | Screen and region capture where supported, semantic observation and session task bookkeeping. Blocks host input including clipboard, shell, files, leases and approval decisions. |
| `trusted-operator` | Enables existing owner-level channels, including direct shell, file and desktop input with the agent user's authority. |

For a supervised, isolated test machine where all clients are trusted, run `DESQLO_HOST_PROFILE=trusted-operator desqlo-agent run`. Stop that process and start with `DESQLO_HOST_PROFILE=observer` to return to observation. Verify the browser's **View only** indicator or the MCP connection's `observer` field. Headless observers use the Aether tab.

**Exposure remains significant.** Screen pixels, accessibility names and window titles can include secrets. A compromised relay or browser distribution path remains a concern. Without a local browser pin the profile applies equally to every viewer. A browser, MCP client or arbitrary protocol client on a trusted-operator host can use raw channels outside task governance. Use a dedicated VM with no owner credentials or sensitive mounts for autonomous work. Restrict network access separately.

## Restrict a window to one browser

This experimental restriction protects a timed maintenance window against other authenticated viewers. Keep the host in observer mode during setup.

1. Connect from a trusted browser and compare the displayed fingerprint with the agent enrollment output. Trust the matching device, disconnect and select **Operator key** on its card.
2. Copy the public JSON record to the destination using a trusted local channel. Independently compare the device and operator keys. Use an absolute path inside an administrator-controlled directory. Protect the entire path against edits by the agent account and other users, including via ACLs. On Unix use a regular file readable by the service with no group or other write bits. Avoid network filesystems.
3. Start the agent locally with all three settings. The example grants up to ten minutes.

```sh
DESQLO_HOST_PROFILE=trusted-operator \
DESQLO_OPERATOR_KEY_FILE=/etc/desqlo/operator.json \
DESQLO_OPERATOR_UNTIL="$(( $(date +%s) + 600 ))" \
desqlo-agent run
```

4. Reconnect and check **Operator until**. A missing deadline, missing or invalid file, different device, wrong key, or absent proof leaves the session **View only**. Older clients and MCP stay observers on this configuration. An agent already in observer mode cannot gain access through a pin.
5. Revoke by removing the file or replacing it with a different pin. The agent checks once per second with a one-second read timeout and tears down the operator dispatcher on failure. Keep the path configured. **Unsetting the variable on restart restores the legacy all-viewer grant** if trusted-operator is still selected. Stop the agent or select observer to end the grant entirely.

The browser stores a distinct non-exportable Ed25519 key per device in origin-local IndexedDB. Clearing site data or changing browser profiles requires provisioning again. The client signs each verified connection automatically. This demonstrates key possession only. Same-origin scripts, including malicious code served by a compromised gateway, can request signatures. Neither human presence nor an independently trusted client is guaranteed. A privileged session can affect the OS and start work that survives disconnection. Never authorize an autonomous browser profile with this key.

## Temporary operator access

On a host where you trust every connected client, grant a ten-minute maintenance window with the following foreground command. Set the deadline on the host itself.

```sh
DESQLO_HOST_PROFILE=trusted-operator desqlo-agent run --operator-until "$(( $(date +%s) + 600 ))"
```

The equivalent environment variable is `DESQLO_OPERATOR_UNTIL`. Use an absolute Unix timestamp in seconds. Never recalculate it at each service restart. Without a deadline, trusted-operator stays enabled until reconfiguration. Invalid settings fail startup. A past deadline starts in observer mode.

The host checks wall time and elapsed time. A backward clock adjustment cannot extend the original duration within one process. Keep the host clock accurate across restarts. Expiry drops the relay connection and closes the privileged dispatcher. The agent reconnects as an observer. The browser displays the deadline in local time. A running OS operation may finish, and work outside the agent's process control can survive. Expiry still permits screen and semantic observation.

## Quarantine a device key

Select **Quarantine** on the device card, verify the key and confirm. Complete WebAuthn step-up if required. Affected viewers disconnect and the relay refuses subsequent authentication for the key, including aliases. Other keys keep working. The change persists in SQLite. Old server versions ignore this table, so avoid downgrading a relay while relying on quarantine.

Use **Restore access** only after re-verifying the key and securing the host. The normal agent reconnect backoff may delay its return. If the private key may have leaked, keep the old key blocked and enroll a replacement with a fresh key. Recheck the browser and MCP pins independently.

Quarantine operates on a single relay instance. It cannot isolate the computer from the LAN, revoke an owner's account, protect against a compromised relay, or terminate arbitrary processes. Treat suspected host compromise as an incident requiring separate containment.

## Managing a session task

1. Call `create_task` with a new task ID, principal ID, description and budget. Use `update_task` with state `running`.
2. Pass the same task and principal IDs to `execute_action`, `observe_region`, `focus_window` or `click_element`. Use `get_task_status` to check usage. A missing task ID means the operation is outside task accounting. Principal strings are consistency checks and have no independent identity proof.
3. For interactive Aether actions, acquire a lease and provide the revision returned by `get_environment`. Refresh after a precondition failure. The OS can change between observation and input, and semantic revisions do not cover every pixel change.
4. Use `update_task` with `completed` or `cancelled`. Cancellation prevents future actions charged to that task. It does not stop processes or revoke other sessions.

Task state, leases, audit entries and approvals live in one session. Time waiting for approval counts against the task budget. The agent expires overdue tasks and invalidates pending decisions when they are next checked or listed. A separate browser session cannot supervise an MCP session yet. Approval resumes task bookkeeping only. It never executes the held operation. A new gated action requires another decision. MCP exposes pending requests through `list_approvals` and has no decision tool. The trusted-operator wire protocol still accepts decisions without independent proof of a human approver. Approval IDs remain reserved for the session. When the bounded approval store fills, gated requests fail closed.

## Relay and browser protections

See [session controls](protocol.md#browser-and-session-controls) for origin configuration, live logout, expiry and packet limits. The embedded client restricts scripts and connections to the same origin by default, forbids framing and enforces Trusted Types in supporting browsers. An explicitly configured [observer downlink](direct-downlink.md) adds the approved WebSocket destinations to the connection policy. These headers are served by the gateway. A malicious gateway could replace both headers and application code.

## Next agent assignment

**P0 — Separate operators and agents at the destination.** Review the opt-in [operator proof](protocol.md#operator-proof) and provide a signed independent client. Plan migration away from legacy unrestricted operator profiles. Obtain review before enabling new authority.

- Extend single-browser pins to multiple named principals with individual expiry. Apply local revocation to delegated work. Test that relay metadata, another device and client-supplied principal strings cannot change authority.
- Move task ownership into a host service shared across authorized sessions. Require a verified operator for decisions. Bind a short-lived, one-use approval to the exact task, operation, arguments, target and revision. Show a trusted review surface and test substitutions, cancellation, disconnect and replay.
- Add an isolated worker with a dedicated OS identity or VM, restricted mounts, filtered environment, denied network by default and process-group cancellation. Require task accounting on every worker route. Test isolation with synthetic data. Preserve raw owner channels only for verified operators.

**Release gates still open.** Independently distributed signed client, protected signing and update verification, cryptographic review, multi-instance and reverse proxy tests, remaining queue bounds and decoder fuzzing, dependency and secret scans, ARM64 and recovery tests, and independent security assessment. Record evidence for each before making production claims.

## Remember a browser with an authenticator

The browser remembers the device fingerprint. The host separately remembers one browser public key. With **Start with MFA**, both the browser signature and a fresh authenticator code are required for control. The gateway's own login and passkey requirements still apply.

1. Connect in view-only mode over a trusted HTTPS origin or localhost. Compare the host fingerprint, disconnect and select **Operator key** on the dashboard. Keep this browser profile. A new Cloudflare Quick Tunnel hostname or clearing site data requires pairing again.
2. Stop screen sharing before displaying any authenticator secret. In **Desqlo Agent → Browser access**, paste the single Base64URL code from **Copy pairing code**. Compare all four groups on both screens. Cancel on a mismatch. The code contains the two public keys and a check value. Older launchers can use the legacy public JSON. Never transfer a private key or authenticator seed through the gateway.
3. Add the QR or manual key locally to a time-based authenticator. Enter the current code to verify the pairing. Wait for the next code. Select **Start with MFA**. The ordinary view-only launcher stays available.
4. On the dashboard select **Unlock control**, enter the fresh six-digit code and check **Operator until**. Each verified connection lasts up to 30 minutes. Disconnecting ends that grant. A reconnect returns to view only. Wait at least ten seconds between attempts. Codes are single-use and tolerate the previous 30-second interval. Synchronize both clocks.
5. Select **Browser access** again on the host to revoke. Deleting the local record also ends the grant. A CLI host can use the same local pairing with `DESQLO_HOST_PROFILE=paired-mfa` and `DESQLO_OPERATOR_KEY_FILE="$HOME/.local/share/desqlo/operator/browser.json"`. Do not set an operator deadline in this mode. Keep this file, the attempts ledger and their parent directory private. Never use the secret-bearing record as a public browser record.

This uses [RFC 6238](https://www.rfc-editor.org/rfc/rfc6238) TOTP and signed browser proof inside the encrypted channel. There is no server-side bypass or permanent shell grant. An authorized operator has the account's shell and file permissions and can read credentials available to that account, including its authenticator seed. Only grant control to trusted owners. Use a dedicated development account, keep a stable HTTPS origin and protect the gateway that delivers the browser code. This feature has not undergone an independent security review.
