# Ask Aether for an evidence review

An incident starts with the deterministic **Next check**. Use it directly when the answer is clear. An optional model review can suggest a check for the operator to consider. It cannot launch a test, change the machine, or confirm recovery.

## Operator walkthrough

1. Open **Track recovery** on an active failed suite. For repeat openings within 30 days, choose **Review recurrence** instead. Read the opening failure and **Why this check?** when a comparison is available. Choose **Preview AI review**. No worker receives data at this point.
2. Start with **Revision analyst** and **Evidence reviewer**. Add a **Host analyst** only when a bench difference is also plausible. Confirm that the selected names belong to approved providers. There are two claims for one analyst or three for two. Check the estimated charges and today's remaining UTC allowance.
3. Read the report cards in **Shared packet** and compare their aliases with the **Local report key**. Expand **Inspect exact JSON** to read the packet before confirming. R1 is the opening failure. Additional R numbers identify up to five other same-suite reports, including a peer when available. H and B labels stand for machines and builds within this one packet. Age is seconds before the newest included finish, and delay is seconds between finish and receipt. The sample can omit older or conflicting runs. Counts alone cannot establish identical test selection, runner or fixture.
4. Choose **Share and start review** only if you approve the entire packet and recipients. Otherwise discard the preview and continue manually. If evidence changed, refresh and preview again. After an uncertain network response, check the incident or Tasks before submitting again.
5. Follow **Aether · AI evidence review** or open the named task in **Tasks**. The timeline shows the assigned workers, their status and how many steps have finished. A finished step may have failed or been stopped. **Analyzing reports** means an analyst is running. If you selected two analysts, they get the same packet without each other’s responses. **Reviewing findings** means the reviewer is checking the packet and completed findings. A failed analyst blocks review.
6. Compare each claim with the local reports, especially contrary results. **Supported** means the reviewer recommends a next check. **Insufficient evidence** and **Rejected** leave the suggestion unapproved. A result can still be wrong even with valid citations. An unsupported or malformed result cannot verify recovery.
7. Decide what to do, record your action and use your own CI pipeline. Only **Check latest run** can link a qualifying [matched passing report](incident-pilot.md). The report must still match the recorded device, suite, revision, timing and counts.

## Return to a review

Closing the browser leaves the mission on the gateway. After reconnecting, open **View incident** in history for the original opening. A recurring failure can have a different review. Compare the frozen **Local report key** with the run you intended to investigate.

If the gateway restarts with the same database after both analysts finish but before the reviewer takes the task, the pending review can continue once the configured workers poll again. **Waiting for workers** may appear between steps. Check **Tasks** and worker availability before launching another review. If you see **Needs attention** or **Review blocked**, inspect the affected step and continue manually if needed.

The restart test checks that the mission and task IDs persist, that the reviewer gets the original findings, and that the estimated analyst charges do not repeat. It does not cover a provider call interrupted in flight, lost databases, expired records or a guarantee about actual provider charges.

## Get the optional worker tools

The published v0.5.0 archives lack these tools. For now, use the matching development checkout. The curl installer and Debian `.deb` packages do not install the worker scripts. A future Mac or Linux `.tar.gz` built with the [worker staging step](../packaging/native/stage-workers.sh) will include them under `./scripts/`. No worker starts automatically.

On a trusted controller with Python 3.10 or newer, verify the archive against the release checksum and match its version to the gateway. Replace the example path below. Use a new private directory for each version and worker identity.

```sh
archive=/absolute/path/to/desqlo-release.tar.gz
umask 077
controller=$(mktemp -d "$HOME/desqlo-worker.XXXXXXXX") &&
  tar -xzf "$archive" -C "$controller" ./scripts &&
  cd "$controller" &&
  python3 -B scripts/model_worker.py --help
```

Keep `scripts/model_worker.py`, `scripts/delegate.py` and `scripts/README.md` together. The help command runs offline without credentials or pip dependencies. Read the [worker guide](../packaging/native/worker-guide.md) before provisioning credentials. Store credentials separately from the extracted files.

## Administrator setup

Use the gateway, web assets and worker scripts from the same checkout. These controls postdate 0.5.0. Keep observer Agents and model workers separate. The temporary [bench drill](bench-walkthrough.md) deliberately runs without model policy.

1. [Provision worker tokens](model-workflows.md#provision-the-workers) for an analyst and a distinct reviewer. Add a second analysis identity for optional parallel work. Run each worker under a separate restricted identity with its own owner-only token file. Do not give it an enrolled Agent config, shell tools, an operator pin or desktop access.
2. Configure [adaptive routing](model-workflows.md#adaptive-routing) with the same names, exact roles and per-claim estimates. Restart the gateway with that policy. With the sample rates, first plus auditor costs an estimated 30 cents and adding second brings it to 45 cents.
3. Start the [worker command](model-workflows.md#provision-the-workers) with `--poll` for each role. Each must have polled within 45 seconds. Check **Tasks** for availability. A worker exits when its local job limit is reached. Set the provider's actual spending limit separately.
4. The default endpoint accepts OpenAI-compatible chat completions. Add `--incident-json-schema` only if the provider supports strict structured responses. A separate local option, `--incident-ollama-chatml`, uses a preinstalled ChatML-compatible model on an isolated Ollama loopback service with cloud features disabled. Use a numeric HTTP loopback origin and explicit port. This mode checks local metadata and sends a schema to native generation. It does not download weights. The service must be trusted. For local-only operation use an owner-only placeholder file for the required model key, distinct from the worker token. Native incident requests send no key. Ordinary text assignments still use the configured chat endpoint.

### What can leave the gateway

The full report key, original revisions, absolute timestamps, device IDs and exact incident association are retained locally with the mission. Providers receive fixed instructions and titles, aliases, counts and relative times. The reviewer also receives analyst text. The gateway owner can read these records. Aliases reduce exposure but distinctive counts or timings can still identify a run. Treat all findings as untrusted text. Distinct worker credentials separate roles but cannot prove independent judgment or different models.

### When work stops

Use **Stop AI review** to cancel unfinished claims. A call already sent to a provider may still be billed. Late results are refused. There is no automatic backup, substitution or retry. The gateway checks estimates at launch and enforces the shared budget at claim time. Other jobs can consume the remaining budget and delay queued work. Stop a waiting mission that should no longer run. If the policy, evidence, workers or provider are unavailable, keep using the manual check.

## Reproduce the review on loopback

From a development checkout with the [browser test prerequisites](../tests/e2e/run.sh), run the focused integration test with an unused local port and cached dependencies.

```sh
CARGO_NET_OFFLINE=true npm_config_offline=true DESQLO_E2E_PORT=18449 \
  tests/e2e/run.sh incident-stack.spec.mjs -g 'Aether analysts'
```

The [example on the landing page](../site/index.html#evidence) follows the [test fixture](../tests/e2e/evidence-mission.mjs). H1 on B1 has nine passes and one failure. H2 on B2 has ten passes. Both host and build changed, so these observations alone cannot identify the cause. The scripted reviewer recommends comparing H2 on B1 with H1 before changing the fixture.

The test uses temporary credentials, observer processes and three workers talking to a scripted loopback endpoint. It checks the packet, analyst isolation, reviewer ordering and retained results after leaving the page. It also exercises rejection, provider failure, cancellation and budget limits. This demonstrates orchestration with fixed answers. Model quality, provider independence and real hardware recovery require separate evaluation.
