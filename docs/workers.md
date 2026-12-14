# Agent discovery and isolated checks

Two independent controls are available. Discovery shows launcher names on enrolled computers. A worker runs a preconfigured offline check using a separate delegate inbox. Neither requires an open desktop session. A worker can run on a server with no Desqlo desktop agent installed.

## Find agent tools

For private session discovery choose **Encrypted Aether** in setup or set `DESQLO_DISCOVER_AGENTS=encrypted`. Authorized workspace or Configure operators also receive a session inventory. For dashboard visibility set `DESQLO_DISCOVER_AGENTS=1` in the **host agent service** environment and restart the agent. The default is off. For a foreground session use

```sh
DESQLO_DISCOVER_AGENTS=1 desqlo-agent run
```

In dashboard mode the agent checks common per-user tool directories, configured agent bins and the first 64 absolute directories of its own PATH on connect and about once a minute. It checks executable file metadata for `codex`, `claude`, `copilot`, `opencode`, `freehand`, `agy` or `antigravity`, `cursor-agent`, `aider`, `ollama` and `gemini`. It never launches them or reads credentials, process arguments or project files. A service account may see different launchers than the signed-in user. GUI-only installations, shell aliases, editor extensions and unknown tools may be absent.

The command center shows **Agent CLIs** on reporting online hosts. Search for a launcher such as `freehand` or `opencode`. A blank inventory line means inventory is unavailable or disabled. **None detected** means discovery ran without finding a matching executable. The relay and inventory readers see capability tags `agent-inventory:v1` and `agent-cli:<name>`, including via MCP discovery. These are untrusted presence hints. They give no version, model, licensing, login or process-state guarantee. A launcher name grants no execution rights.

## Run an offline worker

1. On a dedicated Linux worker, prepare an operator-reviewed Docker image with a fixed entrypoint that tests the code **inside the image**. It must run as UID/GID 65534 without network, writable source directories, declared volumes or secrets. Use an isolated VM for untrusted code. Docker daemon access is highly privileged. Keep it away from desktop agents, untrusted workspaces and model processes.
2. [Register a separate delegate](delegation.md#register-an-inbox), for example `checks-linux`. Place the token on the trusted worker with mode 0600. Keep the worker scripts in an operator-controlled directory. Use a clean Docker configuration with no injected proxy credentials.
3. Inspect the reviewed local image. Verify its full image ID independently. Supply that fixed ID to the worker at startup. Do not resolve a mutable tag automatically on restart.

```sh
docker image inspect --format '{{.Id}}' my-reviewed-checks
python3 -B scripts/check_worker.py --server https://desk.example.com \
  --token-file "$HOME/.desqlo-inboxes/checks-linux.token" \
  --image "$APPROVED_IMAGE_ID" --timeout 300
```

4. Expand **Tasks** on the dashboard. **Ready** means an unexpired delegate reported its image within 45 seconds and has no queued or running work. **Busy** includes waiting assignments. This is a self-report, independent of any device or discovery tags. Use one worker per dedicated inbox. A worker checks for assignments every ten seconds. Rotate credentials before the 24-hour expiry and restart the worker with the new credential.
5. Choose **+ New task**, give it a title and select an **Offline check** under **Execution**. Choose a specific worker or **Automatic** for a matching image. Verify the full ID in the dialog. If no worker is ready only manual handoff is available. Automatic assignment selects a fresh idle worker for the same image at creation and reserves its queue transactionally. Busy, expired or stale workers are excluded. Cancel and create a new task to change an isolated assignment.
6. Read the result in **Tasks**. Exit code zero means the image entrypoint succeeded. Other exit codes or a time limit report failure. Logs stay out of Desqlo. Use [JUnit reporting](command-center.md#publish-test-results) separately for test counts. No automatic checkout, live workspace mount or access to other machines occurs.

## Boundaries and recovery

- The worker compares the local image ID with the queued assignment before claiming. Manual jobs are ignored. No task title, instructions, token, command override or host directory is passed to the container. The Docker runtime uses no image pulls, no external network, no Linux capabilities, no privilege escalation, a read-only root, a 64 MiB temporary filesystem, 64 processes, one CPU and 512 MiB memory. Verify your runtime enforces these limits.
- One invocation with `--once` checks the inbox once. The normal worker polls continuously. While running it checks the assignment about every two seconds plus network latency. Cancellation, revocation or lost contact triggers best-effort forced removal. An operation may finish before cancellation is observed. The timeout is a supervisor limit, not a kernel deadline.
- A crash, forced kill, stalled Docker daemon or lost response can leave an orphan container or a running claim. Check `docker ps -a --filter name=desqlo-check-` on the worker and inspect the task before manual cleanup or retry. The worker does not replay running claims. After a worker stops, its last presence can remain visible for up to 45 seconds.
- A compromised relay could cause repeated runs of the approved check or falsify results. Keep checks side-effect free and rate-limit resource use outside Desqlo. The worker does not accept model prompts. [FreeHand](delegation.md#optional-microsoft-freehand-handoff) still requires isolated local review.

## Verify locally

Run `python3 -B tests/check_worker_test.py` for policy and cleanup tests. On Linux with Docker and a static C toolchain, `bash tests/worker_smoke.sh` imports a tiny local fixture, checks runtime restrictions and removes it. With the regular E2E prerequisites, `bash tests/worker_smoke.sh tests/e2e/run.sh` also exercises browser assignment, automatic selection, execution and result reporting.
