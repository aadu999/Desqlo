# Parallel analysis and independent review

Use the command center to assign text tasks to authenticated workers, combine results and require a second delegate to review them. No enrolled computer or remote viewer is needed. This workflow sends text to a configured model provider. It has no shell, file, desktop, browser or deployment tools.

For an active failed suite, [preview a redacted Aether evidence review](incident-ai.md) before sharing any reports with model workers.

## Launch a mission

Start from **+ New task**, **Ask Desqlo → Draft task** or **Test history → Investigate**. Enter a title and goal with the evidence you want the workers to use. Under **Execution** choose a mission, check each worker's name and activity, optionally set the earliest start and choose **Launch mission**. The server queues the entire workflow in one transaction.

| Goal | Execution | Maximum worker claims |
|---|---|---:|
| Get a concise recommendation | Plan + review | 2 |
| Challenge an assumption independently | Parallel challenge + review | 3 |
| Improve a proposal against explicit acceptance criteria | Critique + revision | 4 |

![Mission setup in Chromium with three synthetic workers](images/mission.png)

**Example** — Ask whether a release is ready when Linux passed and macOS results are missing. For the revision workflow enter a criterion such as “Require a passing result on both systems for the exact release commit. Identify missing evidence.” The planner drafts, the critic checks it, the planner revises once and a separate reviewer receives all three findings. For a parallel challenge, the second analyst works independently from the same goal, without seeing the first answer.

**Worker setup** — Register one analyst and a reviewer for the two-step option, or two analysts and a reviewer for all options. See the setup below. Run the workers with polling enabled and enough job budget. The planner needs at least two claims for critique and revision. Registration alone does not start a worker. The picker prefers recent polls. Each role stays pinned to the name you confirm. Distinct names can still use the same underlying model or operator.

**Results** — Open the task ending in **Brief** for the decision and linked inputs. The reviewer is asked to reject unsupported claims. Rejections and provider failures appear as failed steps. Read the returned explanation. A failed prerequisite blocks later steps. Approval grants no host or deployment rights.

**Stop and spending** — Use **Stop mission** on any unfinished step to cancel all waiting and running steps. Finished results remain. Late updates are rejected. Provider calls already in flight can finish and incur charges. The gateway disables requeue for mission steps. Before launching a replacement, check the board and provider usage. The claim limit bounds assignments, not dollars. Set provider spending limits separately. The Ask Desqlo allowance covers the gateway advisor only.

**Data shared** — All workers and their configured providers receive the title, goal and any criteria. In revision mode each successive worker gets all earlier results. The relay can read these records. Review sensitive fields before launching. Missions do not inspect a repository or rerun tests on their own.

### Mission recovery

Enable [adaptive routing](#adaptive-routing) and register one extra, distinct analysis worker in the gateway policy. Choose **Backup analyst** before launching a mission. Recovery is off by default. The picker shows the increased maximum claim count. Check that you trust the backup's provider with the same goal and inputs.

![Selecting an optional backup analyst in a synthetic mission](images/backup.png)

The first explicit analyst failure can move the same step to the authorized backup. The gateway checks that the required inputs are still completed and the reviewer is waiting. It preserves input links, increments the step revision and clears the failed response. The backup receives the original instructions, a request to reassess assumptions independently and the completed inputs. The failed worker's output is excluded. Completed status records a workflow checkpoint. It cannot establish that a finding is true.

The backup consumes at most one extra claim across the whole mission. Normal budget and role checks apply at claim time. Open a mission step to see the original and replacement workers. If the backup is offline, the step waits. Use **Stop mission** to cancel remaining work. Revoking an unused backup removes its authorization.

A second failure, an uncertain running call, cancellation or a review rejection never triggers a retry. Successful recovery continues through the same independent review gate. No host actions or new steps are authorized.

### Teach the mission picker

Open a completed or failed model task claimed after this upgrade. Select **Useful** or **Not useful**. A rejection can be valuable if it caught missing evidence. Reopen the task to change or clear your rating. Only the authenticated owner can rate, subject to the same step-up checks as task creation. Ratings have no effect on approval, dependencies or execution rights.

The board shows useful results over total ratings for each worker. Mission defaults consider role and availability first. Within the same availability state, workers with fewer than three ratings have a neutral score of 0.5. For three or more, the score is (useful + 1) / (rated + 2), which softens the influence of small samples. Recent polls and then name break remaining ties. The owner can override every recommendation. This measures subjective usefulness across retained work, not accuracy or expertise on a particular topic.

Ratings stay in the gateway database and are excluded from the default advisor request. They expire with task history. Rotating credentials under the same registration preserves feedback. Revoking a worker removes its ratings and prevents a new worker with the same name from inheriting them. Ordinary automatic task claims continue to use the first eligible poller.

### Why these workflows

[Dean W. Perkins's post](https://x.com/deanwperkins/status/2131722923748589713) highlights patterns described in [Anthropic's guide](https://www.anthropic.com/engineering/building-effective-agents). Use the cheapest workflow that answers the question. One analysis task handles a simple request. Named routing, chained inputs, parallel work and one bounded critique cycle handle more involved decisions. The owner selects a fixed workflow. The model cannot create additional steps. The [browser evaluation](../tests/e2e/tasks.spec.mjs) checks ordering, evidence flow, claim counts and rejection using synthetic responses. It does not measure real model accuracy.

## Adaptive routing

Choose **New task → Execution → AI analysis · Automatic** or **AI review · Automatic**. With a policy enabled, you approve delivery to any eligible model worker in that role. Check the listed providers before submitting sensitive material. Pick a named worker when you require one specific destination. Missions keep their named workers. No routing decision grants access to a host.

Set `DESQLO_MODEL_POLICY` on the gateway service and restart it. For example, this policy budgets $1.55 per UTC day. Match each name and role to a registered model worker.

```sh
export DESQLO_MODEL_POLICY='{"daily_cents":155,"workers":[{"name":"first","role":"analysis","cents":10},{"name":"second","role":"analysis","cents":15},{"name":"auditor","role":"review","cents":20}]}'
```

- Use integer US cents. Each claim costs 1 through 100,000,000 cents. The daily allowance accepts 0 through 100,000,000 cents. A zero allowance pauses new claims. Invalid settings prevent startup.
- Include at most 256 unique worker names. The gateway matches the current registration by name and role. Reusing a name and role retains its policy entry. Remove that entry before assigning the name to a different provider.
- Without this variable, the gateway uses the original first-eligible-poller behavior with no spending limit. Keep the setting on every gateway restart. Changes apply to queued work too. Cancel outstanding tasks before removing restrictions.

### How workers are chosen

At claim time the gateway verifies the credential, role, schedule, dependencies, review independence and available allowance. Automatic selection considers idle workers that polled in the last 45 seconds, including the caller. After three owner ratings, a worker's score is (useful + 1) / (rated + 2). Other workers start at 0.5. Ties favor fewer pinned waiting jobs, then lower cost, then name. When the highest-ranked worker next polls, it can collect the task. A worker that stops polling ages out. A pinned task waits for its assigned worker.

### Spending and approval

![A synthetic gateway pauses the next task after reaching its daily allowance](images/routing.png)

Open **Tasks** to see today's remaining allowance, configured prices and waiting steps. The gateway debits the claim and assigns the work in one database transaction. Concurrent polls share the same balance. Empty polls cost nothing. Cancellation, failure and worker crashes do not refund a claim. A retry consumes another claim.

A mission can pause partway through because each step draws from the shared balance when claimed. Waiting work becomes eligible again at midnight UTC if the new allowance covers it. Cancel any work you no longer approve. Raising the allowance requires changing the gateway configuration.

Prices are fixed estimates supplied by the operator. The balance excludes Ask Desqlo, manual work and independent provider usage. Keep billing limits at the provider. The separate historical cost calculator uses your browser inputs and cannot change the gateway allowance.

## Mission supervision

Open **Tasks** to see model work that needs attention. A delay affecting three waiting steps appears ahead of one affecting a single step. Select a warning to inspect the task and its inputs. A shared descendant counts once per warning. Counts use the current task board and can overlap across warnings.

![A stalled planner, alternate worker and seven days of synthetic claim estimates](images/supervision.png)

| Signal | When it appears | What to check |
| --- | --- | --- |
| Stalled | Five minutes without a running task update | Check whether a slow provider call is still active before retrying. |
| Unavailable | A step has been eligible for at least a minute without an eligible worker currently busy on fresh work or polling within 45 seconds | Check worker registration, the pinned name and connectivity. |
| Blocked | A direct input failed, was cancelled or is missing | Inspect the input before starting another run. |

These rules identify likely delays. They cannot predict whether the model will produce a good answer. Suggestions use recent polls and the existing owner rating order. They exclude workers already attached to the mission or direct inputs. A suggestion grants no authority. Review provider access and costs before stopping a mission and creating a replacement. Existing requests may still incur charges.

For unattended monitoring enable `DESQLO_FLEET_EVENTS=1` on the gateway. Every 15 seconds it checks for changes and emits `task_risk_opened` and `task_risk_cleared` JSON events on stderr with time, task ID and reason. The first successful sample after restart announces current risks again. A cleared warning only means its condition ended. The gateway emits `task_monitor_unavailable` if the risk query fails.

### Estimate worker spending

After the first successful model claim, choose today, seven days or thirty days (UTC, including today). Enter the average USD cost per claim for each used role. Rates remain in the current page and apply to the entire selected period. For example, six analysis claims at $0.12 and two reviews at $0.25 give an estimate of $1.22.

The gateway counts all its model worker claims from the upgrade onward. It stores daily totals by role in SQLite, pruning days outside the 30-day window on the next claim. Retries count again, even if a worker never reaches a provider. Empty polls, unclaimed steps, Ask Desqlo and independently run agent sessions are excluded. Reconcile against provider invoices and set limits at the provider.

## Example workflow

1. Create a task called **Risk assessment**. Choose **AI analysis · Automatic** and describe the risks to assess. Include only material the provider is permitted to process.
2. Create **Coverage plan** the same way. Two available analysis workers can run these tasks concurrently. One worker processes one task at a time.
3. Create **Independent review**. Choose **AI review** and select both prior tasks under **Wait for results**. Specify acceptance criteria, such as requiring evidence for each conclusion. You can queue the review before either input finishes.
4. Optionally create an analysis task called **Prepare release notes** and select the review as an input. The notes task receives the review summary. To also share the original analyses, select them explicitly.
5. Expand **Tasks**. Check the progress text, open a task to see its inputs and read the final answer. The board refreshes every five seconds. Short operations may finish between refreshes.

![Browser form selecting two pending analysis tasks for a named reviewer](images/review-task.png)

| Display | Meaning |
| --- | --- |
| Waiting | An input is unfinished or an eligible worker has not claimed the task. |
| Running | A worker claimed it. The latest progress message replaces the previous one. |
| Completed | The analysis returned text. |
| Approved | The review worker reported a positive verdict. This is advisory evidence. |
| Failed | The reviewer rejected the evidence, or the worker reported a failure. Read the result for details. |
| Blocked | A prerequisite failed or was cancelled. Descendants cannot run. Cancel the blocked task and create a replacement with corrected inputs. |

A positive review can release dependent **text tasks**. It does not authorize a deployment, privileged action or security policy change. A named reviewer cannot be the recorded author of a direct input. This separates delegate credentials, but does not establish independent people, providers or models. For stronger independence, operate the reviewer in a separate trust domain with different credentials.

## Provision the workers

Upgrade the gateway and scripts together. On the gateway, create separate credentials using the same database as the running service. Use unique names and a private directory outside the repository.

```sh
umask 077
mkdir -p "$HOME/.desqlo-inboxes"
cd "$HOME/.desqlo-inboxes"
desqlo-server --db /path/to/desqlo.db add-delegate first --role analysis > first.token
desqlo-server --db /path/to/desqlo.db add-delegate second --role analysis > second.token
desqlo-server --db /path/to/desqlo.db add-delegate auditor --role review > auditor.token
```

Transfer each token through your secret manager to its own trusted controller. Use separate owner-only files for the model API key and gateway token. Follow the [inbox rotation and revocation procedure](delegation.md#register-an-inbox). Tokens last 24 hours. Keep the role unchanged during rotation. Revoke before changing roles. Revoking a named worker cancels its running assignments and tasks specifically waiting for it.

On the first controller run the following from the checkout. Replace the example origin and model with a provider you have approved.

```sh
python3 -B scripts/model_worker.py \
  --server https://desk.example.com --token-file /private/first.token \
  --role analysis --model-origin https://model.example.com \
  --model-key-file /private/model.key --model approved-model \
  --poll --max-jobs 10
```

Repeat for the second analyst with its own token. Use `--role review` and the auditor token on the reviewer. Each invocation defaults to one job. Without `--poll` it exits if no eligible work is available. With polling enabled it checks every ten seconds while idle. A local job budget of 1–100 bounds claims per invocation. Configure provider spending limits separately. A task can incur costs even if subsequently cancelled.

### Provider and data boundaries

- The adapter uses Bearer authentication and an OpenAI-compatible `POST /v1/chat/completions` endpoint. Pass the origin without a path. It accepts HTTPS or literal IP loopback HTTP and follows no redirects. Use a provider that accepts `max_tokens` and returns a non-streaming response with a stop finish reason. Review responses must contain a JSON boolean `approved` and a nonempty `summary` string.
- The worker sends the title, instructions and **selected input titles and results**, including future results of pending tasks. These may contain sensitive or malicious text. Only select material approved for sharing with the recipient and model provider. Automatic selection permits any eligible worker for that role to receive the request. Pin a name to narrow that choice.
- The worker retains the model key locally. The configured provider receives it as an authorization header. The gateway can read tasks and results and can influence prompts. It cannot configure the worker's model endpoint via a task. No model-generated commands or tool calls are executed.
- An active role registration makes the option appear in the UI. It does not guarantee a worker is online. Automatic selection uses the first eligible poller. Claims are transactional, respect role and target, and require every selected input to be complete. Model tokens cannot read manual inboxes or advertise Docker images. Each new task can reference up to eight distinct older tasks. Dependencies are immutable and closed inputs are retained while needed for active work.
- Cancellation rejects later updates. An in-flight provider request may finish. A worker crash or lost network response can leave a running claim. Inspect the controller and provider before deciding whether to requeue or cancel. There is no automatic replay of an uncertain claim.

## Progress for existing delegates

Use the [delegate helper](delegation.md#claim-and-return-work) to publish an update after claiming a manual task.

```sh
printf '%s\n' 'Checked two of three suites' | inbox progress "$TASK_ID" "$RUNNING_REVISION"
```

Each accepted update advances the revision. Use the returned revision on the next update or completion. Progress is limited to 500 UTF-8 bytes and final results to 4000. Progress updates are snapshots and are overwritten by the final result.

## Verification

Run `python3 -B tests/model_worker_test.py` and the [browser suite](../tests/e2e/run.sh). The workflow scenario runs two real Python workers concurrently against a synthetic loopback model service and a temporary Desqlo database. It requires no provider account or enrolled computer.

## Scheduled work and recovery

Choose AI analysis or AI review and optionally set **Earliest start** in browser local time, up to 30 days ahead. The gateway checks its own clock on every claim. This is a one-time lower bound. Eligible workers pull work when free, one active job per identity. A busy or absent worker cannot reserve automatic work before claiming it. Named assignments stay pinned. There is no fairness guarantee, recurrence or automatic credential renewal. Renew the same role before its 24-hour token expires and restart the worker with the new token when planning longer delays.

The board shows the last authenticated poll, **Recently polled** for 45 seconds, **Busy** for an active claim and **Stalled** after five minutes without a task update. Polls do not prove the process is still online. A one-shot worker may already have exited. Expired credentials disappear from the worker list.

For individual AI tasks outside a mission, inspect provider activity before selecting **Requeue** on a stalled AI task. This owner action preserves targeting, inputs and timing, clears the progress message and increments the revision so late submissions fail. The original provider request may still finish and both attempts may be billed. The service does not automatically retry, restart failed reviews or requeue shell work.
