# Delegate work without connecting to a device

Sign in to the web command center. Select **+ New task**, and enter a title and instructions. Leave **Delegate** unassigned for **Save draft** or choose a delegate and select **Queue task**. You can do this on an empty gateway. The owner needs no enrolled device, viewer session, desktop privileges or agent connection.

![Creating a task in the command center with the synthetic freehand-lab inbox selected](images/new-task.png)

For text-only model workers, see [parallel analysis and independent review](model-workflows.md). For unattended fixed checks, see [isolated workers](workers.md). The manual workflow below remains available independently.

Expand **Tasks** to review work. Select a draft to assign it, or select queued work to change its delegate before it is claimed. The board refreshes every five seconds. Reopen a task to see its latest details. If a write times out, check the board before retrying.

| State | What happens next |
| --- | --- |
| Draft | The owner can assign or cancel it. |
| Queued | The assigned delegate can claim it. The owner can reassign or cancel. |
| Running | A delegate has claimed the task. This does not prove that a model has started. |
| Completed or failed | Open the task to read the delegate's submitted summary. Verify the evidence separately. |
| Cancelled | Desqlo rejects subsequent updates. Stop any external process separately. |

The board is for a single owner. It stores up to 100 active tasks and displays up to 200 total records. On creation it prunes closed history to the latest 100 plus inputs retained for active workflows. Titles are limited to 120 UTF-8 bytes and instructions and results to 4000 bytes each. Owner writes honor the configured WebAuthn step-up policy. The gateway stores task text in SQLite and can read it. Keep credentials and sensitive output out of this queue. Existing in-session Aether tasks have a separate lifecycle.

## Register an inbox

On the gateway, use the same database as the running server. This example creates the inbox used in the screenshot. Use a private directory outside your repository.

```sh
umask 077
mkdir -p "$HOME/.desqlo-inboxes"
desqlo-server --db /path/to/desqlo.db add-delegate freehand-lab > "$HOME/.desqlo-inboxes/freehand-lab.token"
```

Give the token only to a trusted controller for that delegate through your secret manager. Use one name per worker. The server stores a hash. The credential expires after 24 hours. Repeating the command rotates access to the **same inbox**, including running claims. Revoke before reusing a name for another principal.

```sh
desqlo-server --db /path/to/desqlo.db revoke-delegate freehand-lab
```

Revocation disables access, cancels isolated jobs, returns queued manual work to draft and marks running claims cancelled. Expiry alone preserves work for rotation. Previously downloaded text cannot be recalled. A delegate token cannot log in as the owner, list devices or create tasks. A stolen token can read and submit results for its own inbox until revoked or expired.

## Claim and return work

On a trusted controller with Python 3, use the helper from the repository root. Only HTTPS origins and literal loopback HTTP are accepted. Restrict the token file to the controller account.

```sh
umask 077
inbox() {
  python3 scripts/delegate.py --server https://desk.example.com \
    --token-file "$HOME/.desqlo-inboxes/freehand-lab.token" "$@"
}
inbox list
```

Read the ID and revision from the selected queued item. Use a fresh private directory for the handoff.

```sh
handoff=$(mktemp -d)
inbox claim "$TASK_ID" "$QUEUED_REVISION" > "$handoff/task.json"
```

A claim advances the revision. Use the **running** revision in the response to submit a short reviewed summary. For example, after verifying the result, run

```sh
printf '%s\n' 'Reproduced two failing assertions in the integration suite.' |
  inbox completed "$TASK_ID" "$RUNNING_REVISION"
```

Use `failed` instead of `completed` with a reason if work could not finish. Refresh the inbox on conflict. Concurrent claims cannot both succeed. If a response is lost after claiming, use `inbox list` to inspect running items before doing more work.

## Optional Microsoft FreeHand handoff

[Microsoft FreeHand](https://github.com/microsoft/FreeHand) runs model-selected commands with the permissions of its process. **It has no built-in sandbox.** Desqlo does not run it automatically on the gateway or on a remote desktop.

1. Prepare a disposable, separate VM with only a clean project copy, a low-privilege user, resource limits, restricted network access and the necessary model-provider configuration. Keep the controller, delegate token, host mounts and production credentials out of the VM. The adapter does not provision or verify isolation.
2. Use [Agent → Engineering tools and Set up FreeHand](engineering-tools.md) inside the VM or install and configure FreeHand following its upstream guide. Copy only the claimed task JSON and the trusted adapter into the VM. A task bundle contains untrusted text. Review the queue state and compare the content against the owner request before starting. The file has no independent signature or live revocation check.
3. From the intended workspace inside the VM, run

```sh
python3 /opt/desqlo/scripts/freehand_task.py /inbox/task.json --freehand /absolute/path/to/freehand
```

4. Review the prompt and type the task ID at the terminal to invoke `freehand -p`. The adapter passes the prompt as a single argument, with no shell interpolation. FreeHand itself can execute commands and send workspace data to the configured model provider. Treat its output as untrusted. Keep provider costs and timeouts bounded outside the VM.
5. Review changes and tests independently, then send a short summary from the controller. The adapter never uploads output automatically. Destroy the VM and remove temporary bundles when done.

## API for other controllers

Owner sessions use `GET /api/tasks`, `POST /api/tasks` and `POST /api/tasks/{id}`. Delegate clients send an Authorization Bearer token to `GET /api/delegate` and `POST /api/delegate/{id}`. Updates include the current numeric `revision`, a `status` of `running`, `progress`, `completed` or `failed`, and a nonempty `result` on terminal updates. An inbox grants no shell authority. Other engineering clients can use this same controller interface with distinct tokens.

## Follow-up engineering

Add signed task bundles, independently enforced per-job VM isolation, supervisor-enforced cancellation and provenance for returned results before allowing unattended model dispatch. Test a live FreeHand provider in a dedicated staging environment with synthetic data and a spending cap.

## Other supervised handoffs

Follow the same disposable VM and bundle review procedure as FreeHand. Choose one command locally. The adapter requires an interactive task ID confirmation. Keep the delegate token outside this VM.

```sh
python3 scripts/freehand_task.py /inbox/task.json --codex /opt/bin/codex
python3 scripts/freehand_task.py /inbox/task.json --opencode /opt/bin/opencode
python3 scripts/freehand_task.py /inbox/task.json --antigravity-export /private/review.json
```

Codex receives the request on stdin in read-only mode. OpenCode uses the plan agent and passes the request as an argument visible to local process inspection. Review local configuration, plugins and agent permissions first. Neither mode replaces isolation. Antigravity gets a new owner-only JSON file for manual review and import into your IDE workflow. The adapter does not launch the IDE. Review results before returning a summary through the delegate helper. These commands have fixture coverage only. Check compatibility with your installed client before using real data.
