# Where Desqlo can compete

**First customer to test** — a small engineering lab with one operator maintaining mixed Linux, Mac and Pi test machines. When a physical test fails after hours, the operator needs to triage it from a phone without giving a model their desktop credentials.

## What already exists

This comparison uses upstream project descriptions. It is a positioning hypothesis, not a benchmark or an exhaustive feature audit.

| Project | Existing overlap | Implication for Desqlo |
|---|---|---|
| [Coder](https://github.com/coder/coder) | Self-hosted development environments, WireGuard connectivity and delegated coding agents | Closest overlap in infrastructure. Focus on existing physical test hosts where recreating a workspace loses device state. |
| [Paperclip](https://github.com/paperclipai/paperclip) | Multi-agent orchestration, goals, budgets and governance | A task board and multiple workers alone offer little distinction. Start with an actual failing machine. |
| [Vibe Kanban](https://github.com/BloopAI/vibe-kanban) | Agent workspaces, branch isolation, planning and diff review | Let coding tools handle code review. Tie the decision to a test result on a particular device. |
| [Tailscale](https://github.com/tailscale/tailscale) | Private WireGuard networking | Treat a private network as a useful deployment option. Desqlo does not replace a mesh VPN. |

**Demonstrable today** — publish a synthetic failing JUnit result, open Test history on a phone, choose Investigate, review the summary, then assign parallel analysis and a separate review. The human can inspect the machine through a separate observer session. The model worker needs no desktop permission. Try this against the team's current combination of CI, remote access and an agent board.

**Still missing** — the draft is editable, the gateway can read it and neither a report nor a review proves what happened on the machine. A reviewer identity can share a person or provider with the analyst. A future release should link the original failure, reviewer decision and a fresh passing rerun for the same device, suite and revision, with host-verifiable evidence. Do not market verified remediation or autonomous repair yet.

## Sell a service first

1. Recruit five lab operators who already triage device-specific failures. Watch how each handles one failure today. Record time to an actionable decision, tools opened and whether anyone shared administrator credentials.
2. Offer a **$250 fixed-price pilot** as a pricing experiment. Include setup on up to three customer-owned machines, a JUnit publisher, an alert drill and one guided recovery exercise. Keep control and credentials with the customer. Track support hours and hosting costs.
3. Continue if at least two operators pay, repeat the workflow within 14 days and reduce median triage time versus their baseline. Otherwise interview the non-buyers before building hosted infrastructure. Test ongoing support separately at **$49 per lab per month** with explicit service limits. These are proposed prices, not revenue forecasts.
4. Consider managed hosting only after tenant isolation, audited access, incident response, restore tests and secure client distribution. Keep security fixes available to self-hosters. Avoid pooling customers on this single-owner server.

## Public code and measurement

The Rust workspace declares `MIT OR Apache-2.0` and the crates inherit it. At review time the root lacked license texts and GitHub detected no license. Confirm copyright ownership and scope for the web client, docs, mobile code and third-party assets before publishing license texts. Both declared licenses allow commercial use subject to their terms. Others may also offer services. Changing future terms cannot claw back rights already granted. Get legal review before changing licensing or offering exclusivity.

With GitHub CLI authenticated, run this locally once a week. Store snapshots outside the public checkout.

```sh
umask 077
python3 scripts/adoption.py >> "$HOME/desqlo-adoption.jsonl"
```

The script queries only aadu999/Desqlo on GitHub. It reports stars, forks, detected license and rolling 14-day aggregate views and clones. The [traffic endpoints](https://docs.github.com/en/rest/metrics/traffic) require appropriate repository permissions. Missing access produces null. Never sum overlapping windows. Clones include automation and do not establish active installations. There is no client tracking. Keep voluntary pilot feedback, repeat usage, paid conversions and support cost in a private register.
