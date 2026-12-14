# Agent workflow and security review

Base commit `824b8dfbb263d639780af0e20932ec0865b1b2d6`. This review covers agent discovery, host admission, interactive CLI launch, session output, browser permissions, transport limits and dependency triage. It does not establish that every component is secure.

## How to choose a workflow

| Need | Use | Evidence to check |
| --- | --- | --- |
| Find installed tools | Aether → Coding tools → Refresh agents | A known executable was present. This says nothing about login or service health. |
| Identify running work | Processes → Agentic or All processes | Process name, PID and descendants. Interpreters and GUI helpers can obscure attribution. |
| Send a reviewed prompt | Start task or Review on computer | Check device, selected agent and prompt before submission. |
| Work across agents | Select a source in Task output, choose a different Task agent and use Review handoff | Inspect the last 3,000 UTF-16 code units and edit the excerpt before sharing. |
| Review an approval or continue a session | Open agents | Use the actual terminal. A live process may be waiting for input. |
| Run repeatable unattended checks | [Isolated workers](workers.md) | Check task state, worker identity and evidence separately from interactive output. |

## Security decisions

- Keep launcher discovery opt-in for observers. Encrypted mode sends names to session viewers. Dashboard mode also reveals them to the gateway and inventory consumers. Scans inspect metadata and never invoke tools, package managers or model APIs. The authorization snapshot is separate and requires a new session to change.
- Verify the local operator pin and deadline before enabling the workspace. On Unix the pin must belong to the agent user or root and must not be group or world writable. Revoke the pin when done. A compromised browser with an active grant remains a privileged operator.
- Use dedicated launcher directories outside the project. On Unix check the launcher target and immediate parent directories for ownership and unsafe write permissions. Recheck target, identity and metadata before spawn. These checks cannot secure a compromised host, writable ancestors, interpreters, CLI configuration, or the race between checking and spawning. Protect the entire install tree. Use an isolated account with a trusted PATH and project.
- Strip DESQLO_* variables from child terminals. Other credentials available to that user, user configuration and network access remain available. The agent selector constrains the convenience launcher. It cannot confine someone with shell access. Treat installers and plugins as code running under that account.
- Interactive prompts can be visible in local process arguments, CLI history and provider records. Review every handoff for secrets and instructions from untrusted files or terminal output. Terminal snapshots stay in viewer memory and are cleared on session loss. There is no automatic cross-provider routing or automatic approval.
- Cap incoming agent WebSocket messages and frames at 16 MiB. Restrict sensitive browser APIs on served assets and retain same-origin clipboard access. Continue testing revocation, session limits and message bounds following [OWASP WebSocket guidance](https://cheatsheetseries.owasp.org/cheatsheets/WebSocket_Security_Cheat_Sheet.html).
- OSV flagged the old SQLite binding. The SQLx upgrade brings libsqlite3-sys to 0.40.0 and the repeat lockfile scan cleared [the SQLite finding](https://osv.dev/RUSTSEC-2026-0459). The lockfile retains an optional [chrono maintenance advisory](https://rustsec.org/advisories/RUSTSEC-2026-0543.html). Check active dependencies with `cargo tree --locked -i chrono` on each release target. Repeat the lockfile scan when dependencies change.

## Follow-up priorities

1. Separate task-only authorization from full operator access. A dedicated capability needs isolated filesystem and network policy, independent revocation and a narrow approval channel before it can be offered to less trusted users.
2. Add provider-specific structured status adapters. Distinguish waiting for review, running, completed and failed only when supported by verified events. Keep raw transcripts and prompts out of gateway logs.
3. Offer per-task worktrees and reviewed diff export before parallel writers touch the same checkout. Gate any automatic cleanup on ownership and unsaved changes.
4. Expand release coverage with versioned CLI compatibility tests, real desktop testing on supported distributions and independent review of the cryptographic protocol, update chain and deployment configuration.
