# Desqlo product assessment and delivery plan

Assessment base `f2d228ef383d05dfa5fb83c28132dcefc7f5d04b`. This is a founder-oriented assessment of the checked-out product. YC has no involvement in this review. The recommendations use repository evidence and the owner's reported setup difficulties. No customer interviews, revenue data, retention cohort or market-size study accompanied this review. All commercial targets below are proposed experiments.

**The strongest starting proposition is to help one technical operator complete and verify work across the Mac, Ubuntu and Pi computers they already own.** The product already combines remote observation, reviewed CLI tasks, several model workers and its own relay. The commercial question is whether that combination resolves a repeated, costly problem with less setup and supervision than the customer's current workflow.

A small hardware or engineering lab is a useful first customer hypothesis. The testable job is to investigate a failed device test, assign a bounded task to the appropriate machine, return later and determine whether the issue was fixed. A technical founder maintaining several development computers is a second interview segment. Pick the segment showing stronger repeat use before expanding the message.

The principal weakness is the distance between available capabilities and a reliable, understandable completed outcome. Browser reconnection works for host jobs, while Agent restart loses their retained history. A model mission, a gateway draft and a host terminal have different execution and persistence rules. A growing feature list can hide these distinctions from the user. Improving that journey has higher immediate value than adding another provider logo.

| Evidence in this checkout | Product implication |
| --- | --- |
| [Native setup and upgrade](guided-install.md) offer separate Server and Agent roles, integrated sharing and preserved enrollment. | Explain the role from the user's goal and installed state. Make the next action clear on both native and web surfaces. |
| [Anywhere](anywhere.md) has an owner-operated public relay, UDP negotiation and TCP fallback. | The installed software still needs reachable infrastructure for remote use. Public DNS, certificate issuance and independent-router traversal need separate acceptance evidence. |
| [Host jobs](../crates/desqlo-agent/src/session/jobs.rs) live in an in-memory registry of 24 jobs with 256 KiB tails. | Closing a browser and restarting Agent are materially different events. Expose this before launch and preserve completed outcomes through planned upgrades. |
| [Gateway delegation](delegation.md) stores its own task records and worker claims. | A queued draft does not establish that a computer is executing anything. Show execution destination, acknowledgement and the current blocker. |
| [Allocation](../web/allocation.js) already selects unlocked, verified, idle tools and alternates hosts. | Add a useful editable plan and actionable preflight checks while preserving these checks at dispatch. |
| [Model missions](model-workflows.md) support dependencies, independent named review, budgets and bounded recovery. | Describe the available orchestration honestly. A reviewer response and an exit code each need evidence before an outcome is accepted. |
| [Single-owner database](../crates/desqlo-server/src/db.rs) and [agent security review](agent-security-review.md) describe current boundaries. | A team SaaS offering requires additional authorization, operational and distribution work. |

## Implementation status

This branch adds guided browser setup, explicit draft and queue actions, and a [local planner and results workflow](agent-workspace.md#plan-and-review-across-computers). It checks eligible agents, separates attempted starts from host acknowledgement, filters by task state and lets the operator review selected output with a different tool. A manual export records a decision and excerpts. Durable recovery after Agent restart, verification of a fix on hardware and isolated write access remain open.

## Priority register

The following register covers the major gaps identifiable in this review. It is a prioritized engineering backlog, with acceptance evidence required before changing the product claim. Effort is relative and assumes familiarity with the current code. Exact estimates belong to the owning engineer after design review.

| Priority and gap | Customer effect | Work and acceptance evidence | Effort and dependency |
| --- | --- | --- | --- |
| P0 · First successful connection | New users cannot tell whether to install Server, Agent or both. | One state-aware next action for no device, offline, unverified and connected states. A fresh participant installs the intended role and reaches a verified observer session without engineer intervention. | Small web change now, medium native follow-up. |
| P0 · Execution clarity | A saved or queued task looks like work in progress. | Show destination, host start acknowledgement, approval wait, disconnect and completion separately. No running badge before acknowledgement. Browser reload cannot submit twice. | Medium, spans host and gateway task identities. |
| P0 · Durable task outcomes | An upgrade or reboot erases host results. | Persist bounded job metadata and explicit user-approved output locally, with retention and deletion. Restart marks interrupted jobs accurately. Never automatically replay a command with an uncertain outcome. | Large, storage and sensitive-output policy first. |
| P0 · Result verification | A successful CLI exit can hide an uncompleted goal. | An outcome links the original request, host, tool, relevant revision, returned artifacts and rerun evidence. Human acceptance stays separate from process success. A failing rerun cannot show a verified outcome. | Medium to large, stable task identity first. |
| P0 · Safe concurrent changes | Two tools can overwrite the same checkout. | Offer owned worktrees or explicitly separate directories per coding task, detect conflicts and export a reviewed diff. Cleanup preserves uncommitted user changes. | Large, job ownership and local resource management. |
| P0 · Installer and recovery reliability | Users lose trust before the first useful task. | Fresh install, short-password recovery, upgrade, rollback and state-preservation tests on the supported desktop matrix. Surface permission denial with an actionable OS-specific step. | Medium, maintained release fixtures. |
| P0 · Remote acceptance evidence | A loopback success may fail at a customer's router. | Publish a permissioned staging matrix for separate networks, restricted UDP, relay restart, IPv4 availability and certificate renewal. Record connect and recover times and failure reasons. | Medium, staging devices and repeatable fixtures. |
| P1 · Editable orchestration plan | Users must manually split every request and locate eligible tools. | Produce a reviewable plan from a goal, balance eligible slots, explain missing capacity and preserve explicit dispatch review. Never infer execution authority from the goal text. | Small deterministic planning now, structured execution later. |
| P1 · Durable workflow coordination | Closing the browser loses an unsent allocation and there is no single durable host workflow record. | Versioned plans, dependency edges, idempotent host acknowledgement and reconciled status. Reconnect retrieves the same workflow. Failed prerequisites block dependants. | Large, unified identities and durable host state. |
| P1 · Reliable task status and cancellation | A CLI can be alive while waiting for approval, and descendants may outlive it. | Versioned provider adapters report supported structured events. Distinguish unknown status. Test stop, process-group shutdown and authority revocation independently. | Medium to large, per-tool compatibility fixtures. |
| P1 · Provider setup and health | Discovering a launcher does not establish that it can run a task. | Separate installed, signed in, authorized and tested states. A user-triggered synthetic check reports actionable failure and any expected provider cost. | Medium, provider adapters and existing authorization. |
| P1 · Upgrade-safe client distribution | Ad-hoc Mac identities can create permission friction. | Stable app identity, platform signing and update provenance, staged rollout and tested rollback preserving pairing. Display version mismatch before unsupported operations. | Large, release infrastructure and signing operations. |
| P1 · Recovery and diagnosis | Connection, permission and task failures require log interpretation. | Export a redacted support bundle, show route and capability blockers, document backup and perform restore drills. No secrets or prompt contents in default exports. | Medium, shared diagnostics schema. |
| P1 · Mobile completion path | An owner may need to approve or inspect progress from a phone. | Test sign-in, fingerprint comparison, MFA, task review, approval and results at narrow widths with keyboard and screen-reader access. Respect reduced motion. | Medium, real-device acceptance. |
| P1 · Spend and resource limits | More agents can increase API cost and overload a PC. | Show per-workflow estimates, active slot limits and configured provider ceilings. Distinguish estimates from provider billing. Test concurrent claims against one budget. | Medium, existing model budgets plus host scheduling. |
| P2 · Team access | A shared owner login cannot express team responsibility. | Named users, scoped device and task roles, revocation, auditable actions and tested separation. Design account recovery before inviting teams. | Large, changes the current single-owner model. |
| P2 · Hosted relay service | Self-operated public infrastructure raises setup friction. | Provisioning, capacity limits, abuse response, availability monitoring, regional costs and support ownership. Validate unit economics with actual sessions before launch. | Large, operational dependency. |
| P2 · Fleet operations | Larger deployments need controlled maintenance. | Inventory freshness, device groups, compatibility policy, scheduled rollout and rollback with retained outcomes. | Large, reliable upgrades and scoped authorization. |
| P2 · Broader desktop support | Customers may require platforms beyond the tested native matrix. | Publish the support matrix and require installer, permission, capture, input and lifecycle evidence for each added target. | Large, follows demonstrated customer demand. |
| P2 · Integrations and distribution | Every workflow needs manual movement between tools. | Start with the most-used pilot issue tracker or CI artifact source. Link evidence and deep-link to the exact device outcome without granting execution. | Medium, stable task identity first. |

## Delivery sequence

Build the current release increment around activation, a reviewed allocation plan and visible outcomes. Dashboard onboarding and deterministic planning can ship independently with focused tests. Explicit outcome presentation can improve immediately where existing records support it. Durable host storage, worktree isolation and unified workflows need their own designs and migrations. Current parallel implementation must not label those larger items complete merely because the interface has a new card or plan button.

Use the existing six engineering responsibilities with one integration owner. Viewer owns onboarding, mobile and plan review. Host owns lifecycle, local outcomes and isolation. Autonomy owns workflow identity, dependencies and budgets. Relay owns connectivity and gateway authorization. Stream owns measured capture and transport behavior. Review checks the combined diff and acceptance evidence. Each concurrent writer uses an independent worktree from the recorded base. The integration owner resolves shared contracts and runs the repository's required checks. Adding agents should increase independent coverage and implementation throughput only where ownership is clear.

A four-stage delivery sequence limits dependencies.

1. **Activation and clarity.** Ship the current onboarding, reviewed planning and outcome presentation improvements. Measure a fresh observer connection, one acknowledged task, browser closure and result recovery. Publish which parts are still transient.
2. **Reliability.** Design and implement durable host outcomes, safe interruption semantics, isolated coding workspaces, provider status and a restore drill. Gate release on supported Mac and Ubuntu acceptance. Keep the user's current engineering network tests on loopback. Run separate-network staging only when that environment is explicitly available and authorized.
3. **Repeat use.** Add durable workflow coordination, the highest-value integration and resource controls around the workflow customers actually repeat. Compare observed triage time and support effort with each customer's baseline.
4. **Scale.** Consider team authorization and managed relay hosting after repeat use, willingness to pay and operational costs are measured. A broad enterprise feature set has a high cost before these signals exist.

## Customer test

Compare against the operator's current workflow of remote access, a terminal and issue tracking. Ask for the last three incidents and observe a repeatable failure. Count elapsed time to an accepted result, manual handoffs, wrong-host actions, approvals and support requests. Do not count a generated answer as a resolved incident. The [positioning and pricing experiments](product-strategy.md) give a starting point for the offer.

Run a two-week learning pilot with five operators from the chosen segment. Observe their baseline on one real recurring workflow, then have each enroll up to three owned machines and repeat that workflow. Offer a clearly scoped paid pilot and record actual payment separately from stated interest. The founder owns recruitment and pricing. Engineering owns reliability measurements. The operator decides whether the returned evidence solved their original problem.

| Proposed pilot signal | Definition and decision threshold |
| --- | --- |
| Activation | At least four of five participants reach a verified observer session and acknowledged task within 15 minutes, without an engineer operating the setup. Record the setup start time and each blocker. |
| Reliability | At least nine of ten controlled browser-close and reconnect drills recover the same task and result without duplicate execution. Count interruptions and unknown outcomes separately. |
| Repeat value | At least three participants use the same workflow on three distinct days within 14 days. Exclude scheduled demos and the initial setup session. |
| Outcome improvement | Compare time from failure observation to an operator-accepted result against that operator's baseline. Continue only if repeated observations show an improvement worth the setup and supervision cost. |
| Willingness to pay | At least two participants actually pay for the defined pilot. Treat this as an early signal with a small sample, not product-market fit. |
| Delivery economics | Record founder support minutes, relay transfer and provider spend per accepted outcome. Set a sustainable price only after these costs are observed. |

Use an opt-in pilot ledger with participant IDs, milestone timestamps, outcome decisions and costs. Record aggregates without desktop content, credentials or task transcripts. Request tracking consent separately from product access. Existing GitHub clone and star counts do not establish product usage.

The unresolved business decisions are the first customer segment, acceptable setup burden, hosted-service responsibility and pilot price. The founder should decide them from interviews and paid usage. Engineering should propose retention defaults, task authority and interruption semantics for owner review because they affect sensitive output and the meaning of completion. No change to remote authority, provider disclosure or public deployment follows automatically from this assessment.
