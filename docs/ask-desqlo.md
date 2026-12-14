# Ask Desqlo

Use **Ask Desqlo** in Command Center for a second opinion before choosing a worker. No enrollment, viewer session or model worker is required. The assistant can suggest an investigation and help you draft it. It has no tools, task assignment authority or host credentials.

![Ask Desqlo in Chromium with synthetic reports and a simulated answer](images/advisor.png)

## First question

1. Select **Prioritize**, **Find blockers** or **Challenge**, or type your own question.
2. Expand **Review evidence** to inspect and edit what will be shared. Check **System instructions**, the provider and the remaining daily allowance.
3. Choose **Ask once**. The gateway applies the owner's configured step-up policy. This sends one provider request. Closing the dialog after sending cannot recall it.
4. Check the suggestion against the source reports. **Draft task** copies the answer to a new unsaved form with no assignee. Edit the content before saving or delegating it. Anyone receiving the task can read the copied text.

The overview uses the dashboard snapshot at the time of opening. Refresh stale data first. It sends host and alert counts, task status counts from the visible board, and up to 12 latest per-host, per-suite summaries, prioritizing failures. The overview also counts recurring device and alert pairs over 30 days and includes the observed failure openings per reported suite. These counts reflect retained [incident history](command-center.md#incident-history). Worker ratings stay out of the overview. Host numbers and revision aliases apply only within that snapshot. The host label lookup stays in the browser. Suite names and timestamps can still reveal project information. Task instructions, results, desktop frames, files and terminal output are excluded by default.

## Plan a mission

1. In **Ask Desqlo** select **Plan a mission**. State the decision you need and constraints. For example, “Should we release today? Linux passed. We have no macOS result. Require both platforms.”
2. Inspect **Review evidence** and remove sensitive fields. Select **Build plan** to spend one advisor request. The response recommends a workflow, explains why, identifies missing evidence and proposes acceptance criteria. Changing the question or evidence clears the suggestion.
3. Choose **Review mission**. Check the original goal, the model's summary, the acceptance criteria and the named workers. You can change them. The browser suggests registered workers by role and recent activity. Worker names and rates are not part of the default planner request. An absent role leaves an unassigned draft. You can save it or explicitly choose another workflow.
4. Optionally expand **Estimate worker cost** and enter typical USD costs per analysis and review, using up to four decimal places. At $0.12 per analysis and $0.25 per review, a parallel challenge estimates $0.49. The revision workflow estimates $0.61 because the planner works twice. Rates stay in the form. The estimate excludes the advisor request and cannot enforce a provider billing limit.
5. Confirm all recipients, review the text they will receive and optionally set an earliest start. Only **Launch mission** queues the selected workflow. See [worker setup and cancellation](model-workflows.md#launch-a-mission). The gateway rechecks roles and the step budget. A successful launch grants no shell, repository or desktop access.

![Mission proposal from a synthetic provider in Chromium](images/planner.png)

The advisor must return a single JSON object with a supported workflow and bounded text fields. The gateway rejects extra fields, including worker assignments, tool calls and scheduling instructions. An invalid proposal can still consume an advisor request. No automatic retry or launch follows. The model can misstate evidence or repeat sensitive information in its summary. Check the full draft before sharing it with worker providers.

## Challenge a diagnosis without spending credits

Expand **Test history** and choose **Challenge the diagnosis** on a failed run. This calculation runs locally even when AI is off. Supply full revisions with the [JUnit publisher](command-center.md).

![A two-host comparison with two missing checks](images/experiment.png)

Suppose build host A fails on commit X and QA host B passes on Y. Four simple patterns fit. Run X on B under the same conditions. A pass contradicts the claim that X alone always fails. A failure contradicts the claim that only A fails. The second cross-check is Y on A.

| B on X | A on Y | Pattern consistent with those four outcomes |
|---|---|---|
| Pass | Fail | Host A alone |
| Fail | Pass | Revision X alone |
| Pass | Pass | Only the A and X combination |
| Fail | Fail | Either host A or revision X |

Select a passing comparison from a different host and commit for the same suite, same total, no skips, within 24 hours. A mixed outcome, changed total or skip for a compared cell suspends inference. Quarantined devices are excluded. Missing checks prefer an online peer. **Draft cross-check** records the predicted outcomes in an editable draft. Run tests independently and republish the results, then reopen the comparison. **Ask Desqlo** inside this view shares the specific matrix, full device IDs and revisions when you submit it. Review and redact them first.

The table describes a selected pair under deterministic assumptions. Equal counts cannot prove identical tests. Clock skew, flaky tests, shared infrastructure, changed test selection or fabricated reports can undermine conclusions. No task automatically executes, closes or certifies a fix.

## Split work between computers

1. Pair and verify each computer separately in the same browser. Configure a project and allowed coding tools on each host. See [host task setup](../README.md#macos).
2. Unlock one host, then open **Task manager** or **Aether → Split work**. Choose **Add computer** to connect another verified online host. Enter that computer’s own authenticator code if prompted.
3. Enter one instruction per line and choose **Split and assign**. For a single goal, **Suggest with AI** shows the destination and goal before sending one request. The gateway shares only the goal and planning policy. Hostnames, terminal results and desktop contents stay out of this request.
4. Review each editable part and its computer and agent. Desqlo spreads work across computers first. Each idle agent accepts one part. For example, use Codex on your Mac to review tests, Claude on Ubuntu to inspect documentation and OpenCode on your Mac to review accessibility. Assign disjoint files or independent worktrees for parallel edits.
5. Choose **Review assignments** and verify the exact prompts before running. A batch allows up to 12 tasks. Each CLI keeps its own normal approval prompts. Open a terminal to respond. A process exit alone does not establish a successful result.
6. **Close task** releases that agent for reuse. Disconnecting a secondary computer clears its terminals. Disconnecting the primary computer ends the group. This is a live session. For durable queued jobs, use [registered workers](model-workflows.md).

## Gateway setup

AI starts disabled. In the local **Desqlo Server → AI providers** window, select a provider, paste a model ID supported by your account and enter a limited API key. Save one profile per provider. Reopen **Settings** or **Ask Desqlo** on the dashboard to see the available models. No account probing or provider requests occur during discovery.

The gateway checks `~/.local/share/desqlo/providers` under its own account. The directory must be private (0700). Each profile has a model ID in `<Provider>.model` and an API key in `<Provider>.key` (0600). All gateways running under this account share profiles. Remove a profile locally and revoke the key at its issuer if needed. The browser receives the origin and model only.

| Profile | API |
| --- | --- |
| OpenAI | [Chat Completions](https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create) |
| Anthropic | [Messages](https://platform.claude.com/docs/en/api/messages/create) |
| Gemini | [OpenAI compatibility](https://ai.google.dev/gemini-api/docs/openai) |
| NVIDIA | [NIM chat completions](https://docs.api.nvidia.com/nim/reference/llm-apis) |
| Groq | [OpenAI compatibility](https://console.groq.com/docs/openai) |

For a custom OpenAI-compatible endpoint serving `/v1/chat/completions`, configure the server process and restart it. Use a dedicated, limited inference key in an absolute file readable only by the gateway account (mode 0600). Keep secrets outside the checkout.

```sh
export DESQLO_AI_ORIGIN=https://api.openai.com
export DESQLO_AI_MODEL=gpt-4o-mini
export DESQLO_AI_KEY_FILE=/private/desqlo/inference.key
export DESQLO_AI_DAILY_CALLS=10
```

Choose a text model supported by your account. OpenAI uses `max_completion_tokens`. Other profiles use `max_tokens`. A local service may use HTTP on 127.0.0.1 or [::1] with an explicit port. A nonempty key file is still required. The client disables proxies and redirects. Requests must match a configured origin and model pair.

The SQLite allowance counts attempts per UTC day across the gateway database, including failures. Default 10, configurable from 1 to 1000. One request runs at a time per process, with a 45-second provider timeout, 600 output token request limit and 256 KiB response limit. Question and evidence limits are 600 and 6000 UTF-8 bytes. Token usage is shown when reported. Set monetary limits at the provider too.

**Trust boundary** — unlike a worker-held model key, this optional key is readable by the gateway. A compromised gateway could spend its credits or change the client. Use a separate account or local model for sensitive installations. The endpoint stores only daily call counts in Desqlo. Your provider may retain requests. Model text is untrusted and rendered as plain text. Configuration and billing stay separate from [delegated workers](model-workflows.md).
