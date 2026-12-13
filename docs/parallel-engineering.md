# Parallel engineering in Desqlo

The repository ships six specialists for each of four clients. Choose the role from the client running in its assigned worktree. These profiles guide development of Desqlo. They do not grant runtime access to enrolled machines.

| Client | Native profile directory | Suggested initial assignment |
| --- | --- | --- |
| Codex | `.codex/agents/` | Ask for `desqlo_host` to test cleanup after an input lease ends during dispatch. |
| GitHub Copilot | `.github/agents/` | Select `desqlo-relay` to measure revoke-to-disconnect latency under queue pressure. |
| Google Antigravity | `.agents/agents/` | Select `desqlo-viewer` to verify observer controls and keyboard navigation on mobile and desktop. |
| OpenCode | `.opencode/agents/` | Mention `@desqlo-autonomy` to test device key rotation and denied task transitions. |

Each client also has `desqlo-stream` for codec and benchmark work and `desqlo-review` for read-only review. Codex uses underscores for all role names. Reload the project after pulling. Client versions, workspace trust and organization settings determine profile availability. GitHub-hosted agents may require the profiles on the default branch. Use local Copilot with the checked-out branch until integration.

## Run four jobs from one base

From a clean checkout containing these profiles, use Python 3.11 or newer. The first command previews sibling directories and branches. The second creates them locally.

```sh
python3 scripts/engineering_agents.py --worktrees sprint4
python3 scripts/engineering_agents.py --worktrees sprint4 --apply
```

Open each printed folder in its corresponding client. Give each job one acceptance test and the common base SHA. A hosted job needs its own branch at that SHA. Keep the original checkout for integration. The script never launches clients or pushes branches. Worktrees share Git history and OS permissions. Use separate restricted environments for untrusted work. Run only one end-to-end suite per port or set distinct `DESQLO_E2E_PORT` values.

| Role | Owned paths |
| --- | --- |
| host | `crates/desqlo-agent` |
| relay | `crates/desqlo-server` |
| autonomy | `crates/aether-mcp`, `crates/aether-state` |
| viewer | `web`, `tests/web`, `tests/e2e` |
| stream | `crates/aether-visual`, `crates/aether-bench` |
| review | Read-only combined diff and supplied test evidence |

The integrator coordinates shared protocol changes, workspace manifests, lockfiles, packaging, CI, docs and agent profiles. Agree on the wire contract and fixtures first if more than one lane needs a change. Keep generated outputs out of unrelated commits.

## Handoff and verification

Each writer returns the base SHA, branch, commit, changed paths, tests run, limitations and dependencies. The integrator checks each diff against the common base, integrates prerequisites first, then runs the checks in AGENTS.md and the full browser suite in `tests/e2e/run.sh`. Assign the review role to check the combined result before release. A worktree is safe to remove only after its changes are integrated or preserved and its working tree is clean.

For remote-access comparisons, record hardware, network conditions, relay distance, task completion time, reconnect time, bytes transferred, CPU load and revocation latency. Compare the same application activity and trust requirements. Tailscale provides a network overlay. Desqlo currently relays application sessions. The tile benchmark alone cannot establish relative network performance.

## Operator skills

Open the checkout as a trusted workspace. Ask the client to use `desqlo-setup` for a local gateway preflight or `desqlo-mission-recovery` to diagnose a failed step from redacted evidence. Neither skill grants operational permissions or starts a remote session.

Codex uses the canonical files under `.agents/skills/`. The generator mirrors them under `.github/skills/` for Copilot, `.opencode/skills/` for OpenCode and `.agent/skills/` for Antigravity. Discovery depends on client version and workspace settings. If the client has no skill picker, point it to the corresponding `SKILL.md` file.

After editing the canonical skills run `python3 scripts/engineering_agents.py --generate`, then `python3 scripts/engineering_agents.py --check`.
