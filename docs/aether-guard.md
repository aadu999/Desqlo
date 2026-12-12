# Aether Guard operator guide

## Upgrade behavior

The agent reads `DESQLO_HOST_PROFILE` from its local process environment at startup. Restart the agent to apply a change. Existing deployments without this setting become observers. Unknown values stop startup. Service managers must set the environment on the service itself.

| Host setting | Scope of every connected session |
| --- | --- |
| `observer` (default) | Screen and region capture where supported, semantic observation and session task bookkeeping. Blocks host input including clipboard, shell, files, leases and approval decisions. |
| `trusted-operator` | Enables existing owner-level channels, including direct shell, file and desktop input with the agent user's authority. |

For a supervised, isolated test machine where all clients are trusted, run `DESQLO_HOST_PROFILE=trusted-operator desqlo-agent run`. Stop that process and start with `DESQLO_HOST_PROFILE=observer` to return to observation. Verify the browser's **View only** indicator or the MCP connection's `observer` field. Headless observers use the Aether tab.

**Exposure remains significant.** Screen pixels, accessibility names and window titles can include secrets. A compromised relay or browser distribution path remains a concern. The profile applies equally to every viewer. A browser, MCP client or arbitrary protocol client on a trusted-operator host can use raw channels outside task governance. Use a dedicated VM with no owner credentials or sensitive mounts for autonomous work. Restrict network access separately.

## Managing a session task

1. Call `create_task` with a new task ID, principal ID, description and budget. Use `update_task` with state `running`.
2. Pass the same task and principal IDs to `execute_action`, `observe_region`, `focus_window` or `click_element`. Use `get_task_status` to check usage. A missing task ID means the operation is outside task accounting. Principal strings are consistency checks and have no independent identity proof.
3. For interactive Aether actions, acquire a lease and provide the revision returned by `get_environment`. Refresh after a precondition failure. The OS can change between observation and input, and semantic revisions do not cover every pixel change.
4. Use `update_task` with `completed` or `cancelled`. Cancellation prevents future actions charged to that task. It does not stop processes or revoke other sessions.

Task state, leases, audit entries and approvals live in one session. A separate browser session cannot supervise an MCP session yet. Approval resumes task bookkeeping only. It never executes the held operation. A new gated action requires another decision. MCP exposes pending requests through `list_approvals` and has no decision tool. The trusted-operator wire protocol still accepts decisions without independent proof of a human approver. Approval IDs remain reserved for the session. When the bounded approval store fills, gated requests fail closed.

## Relay and browser protections

See [session controls](protocol.md#browser-and-session-controls) for origin configuration, live logout, expiry and packet limits. The embedded client restricts scripts and connections to the same origin, forbids framing and enforces Trusted Types in supporting browsers. These headers are served by the gateway. A malicious gateway could replace both headers and application code.

## Next agent assignment

**P0 — Separate operators and agents at the destination.** Start with the handshake in `crates/desqlo-agent/src/session.rs`, local configuration, and the dispatcher. Document the authenticated client identity and device binding using an independently reviewed standard construction. Keep older sessions at observer permissions until verified. Obtain review before enabling new authority.

- Bind each session to a host-approved client key, role, device and expiry. Apply local revocation to active sessions and delegated work. Test that relay metadata, another device and client-supplied principal strings cannot change authority.
- Move task ownership into a host service shared across authorized sessions. Require a verified operator for decisions. Bind a short-lived, one-use approval to the exact task, operation, arguments, target and revision. Show a trusted review surface and test substitutions, cancellation, disconnect and replay.
- Add an isolated worker with a dedicated OS identity or VM, restricted mounts, filtered environment, denied network by default and process-group cancellation. Require task accounting on every worker route. Test isolation with synthetic data. Preserve raw owner channels only for verified operators.

**Release gates still open.** Independently distributed signed client, protected signing and update verification, cryptographic review, multi-instance and reverse proxy tests, remaining queue bounds and decoder fuzzing, dependency and secret scans, ARM64 and recovery tests, and independent security assessment. Record evidence for each before making production claims.
