# Fleet command center

Open the Desqlo web app and sign in. The dashboard checks inventory every five seconds. **Needs attention** filters the cards to devices with active alerts or browser key mismatches. Search matches the device label, host name, operating system or [discovered CLI](workers.md). Select a host in an alert or test row to clear filters and focus its card. This does not connect to the machine.

![Browser command center with a failed integration suite on Build runner](images/command-center.png)

Use **Compact list** next to the search and filter controls to compare more hosts at once. **Card view** restores the grid. Desqlo remembers the choice in this browser when local storage is available. Both views keep the same identity checks, quarantine controls and search filters.

![Compact list with device capabilities, pinned identities and connection controls](images/compact.png)

The screenshots show the real web client in Chromium with synthetic API responses. The phone screenshot uses the browser layout.

<img src="images/command-center-phone.png" width="320" alt="Phone layout with a fleet alert, search, filters and layout controls">

## Assign work

Select **+ New task** to save a draft or choose a registered delegate. The queue works independently of device sessions. [Run parallel analyses and request an independent review](model-workflows.md) with role-specific workers. [Set up a delegate inbox or hand off a task to Microsoft FreeHand](delegation.md).

![New task dialog showing title, instructions and a delegate inbox](images/new-task.png)

## Publish test results

Upgrade the server first. Older relays may disconnect a reporting agent when they receive the new message. Reporting is optional and works with the default observer profile. Only the local operator chooses the file path. No remote test runner, shell grant or additional listening port is needed.

1. On Linux or macOS, choose a private directory controlled by the publishing account. Set the same absolute path for the test publisher and the agent service. If they use different accounts, give the agent read access to the snapshot and search permission on its directory. Keep the enrollment key inaccessible to the test process.
2. Start or restart the agent with the setting. For a foreground agent, run

```sh
export DESQLO_TEST_REPORT="$HOME/.local/state/desqlo/tests.json"
desqlo-agent run
```

3. Have the local test job produce a fresh JUnit XML file with individual testcase elements. Run the importer on completion, including failed runs. In a second shell at the repository root, for example

```sh
export DESQLO_TEST_REPORT="$HOME/.local/state/desqlo/tests.json"
python3 scripts/report_tests.py integration results.xml --revision "$(git rev-parse HEAD)"
```

Use the full lowercase SHA of the code actually tested. Omit the revision for inventory-only results. Use a short, non-sensitive suite ID of up to 48 ASCII letters, digits, underscores, dots or hyphens. The importer uses the XML file's modification time, rejects DTDs and limits input to 32 MiB. Preserve the original test exit code in CI. If publication fails, the last accepted snapshot remains visible. Monitor publication errors separately.

4. Expand **Test history**. The agent checks the file every ten seconds and sends changes. Check the host, counts, time and revision before interpreting a result. A successful run supersedes older failures for that suite.

On a failed or empty run choose **Investigate**. Desqlo opens an editable, unassigned draft with the device ID, suite, revision when available, counts and timestamp. Confirm the source and remove sensitive fields before sharing. The draft carries no logs or machine access. Select a delegate or [schedule an AI analysis](model-workflows.md) after review.

![Expanded history showing test counts for six synthetic hosts](images/test-history.png)

The local snapshot and SQLite record each retain up to 20 recent runs **per device**, shared across suites. A busy suite can displace another. Reporting hosts counts devices with retained data, including offline devices. To clear a device's current snapshot, atomically replace its snapshot with `[]`, wait for the dashboard to confirm, then disable reporting. Clearing the snapshot does not erase retained receipts, incident evidence, recovery history or backups.

## Incident history

Expand **Incident history** to see the latest 50 openings, newest first. Select a host to focus its device card. The dashboard highlights an alert when the same device and exact condition (including the suite for test alerts) opened more than once in the last 30 days. A continuous failure counts once even across gateway restarts.

![Two openings of the same integration failure on a synthetic build runner](images/incidents.png)

The gateway samples every 15 seconds even with no browser connected. SQLite retains all open incidents and the latest 1,000 cleared incidents across the fleet. Each row stores the device ID, alert type, optional suite name and gateway observation times. Removing a device from the database cascades to its incidents. Replacing the local test snapshot does not erase incident history.

Times describe what the gateway observed. A short failure may go unseen, downtime can hide transitions and a cleared alert can mean a suite left the report. On busy fleets the retention limit can cause a 30-day undercount. Treat a recurrence as a reason to investigate. Confirm a fix against fresh evidence.

## Recovery log

Start with the [phone walkthrough](incident-pilot.md). The pilot retains a gateway receipt timestamp and a content identifier for each available report. A duplicate does not refresh its receipt. Reports from before this upgrade may lack provenance. A legacy passing record is historical and cannot establish a new recovery.

When a suite fails, choose **Track recovery** or **Review recurrence** beside its alert. Allow one sampling interval for the opening to appear. You can also open **Recovery log** from the command center after an alert clears. Search by host, suite, action, task title or ID, or either commit.

![Reviewing an earlier passing rerun on the synthetic build runner](images/recovery.png)

1. Before rerunning, describe the change and optionally link a completed or failed task. Confirm the full lowercase Git hash you intend to test. The field starts with the failing commit if available. Replace it when testing a new patch.
2. Choose **Record action**. The gateway compares the displayed failure with its current report and checks that the incident is still open. Refresh if the report changed.
3. Rerun the same tests through your usual test pipeline. After the device reports results, select **Check latest run**. The latest result must come from the same device and suite, finish and first reach the gateway strictly after recording, match the expected commit and pass the entire original test count with zero skips. Both baseline and rerun must each be unambiguous and within the previous 24 hours when checked. Future timestamps and quarantined devices are rejected.
4. A mismatch leaves the check pending. **Dismiss** closes it without recording a pass. Neither operation changes alert history. Host summaries cannot prove which individual tests ran or what caused a recovery.

When a failure returns, **Draft verification mission** opens an editable review plan. It includes the previous action and passing revision when available for this device and suite. Treat that text as untrusted. Review the instructions, workers and cost before sharing with a provider. Opening the draft sends no work and grants no host access.

Only the owner can view the log. Changes require step-up authentication. Keep secrets and raw logs out of notes (1,200 bytes maximum). The gateway stores notes, counts, revisions, timestamps and optional task references in SQLite. Task titles can outlive their tasks. There is one pending check per device and suite, with fleet limits of 100 pending and 200 closed records. Deleting a device removes its records.

## Unattended alerts

Enable `DESQLO_FLEET_EVENTS=1` in the server service environment and restart it. Every 15 seconds the server checks current conditions and writes JSON lines to stderr for a local log collector. Route these events through your existing alerting system. No external recipients are configured.

| Condition | Meaning |
| --- | --- |
| Offline or quarantined | The agent is disconnected or its key is blocked. Quarantine takes precedence. |
| Heartbeat overdue | A connected device has no recent contact for 90 seconds. Check the network before reconnecting. |
| Failed or no tests | The latest retained run of a suite has a failure or no passing cases. |
| Results overdue | A retained suite has no result newer than 24 hours. Suites that have never reported have no schedule. |

Deduplicate `fleet_opened` and `fleet_cleared` by device ID and alert. A clear means the condition left the snapshot, which can also happen on eviction. Restarts reannounce current alerts to the log collector without adding duplicate incidents. Short incidents between samples can be missed. Collector failures and server outages need separate monitoring. Database read failures emit `fleet_monitor_unavailable` and recovery emits `fleet_monitor_restored`.

## Agent workflow and rollout review

Call `fleet_alerts` for current issues without opening a viewer. Use `list_devices` for the retained runs. Both use existing inventory permissions and local device filtering. Missing fleet pins are reported as missing or unverified. Use a protected [local fleet file](aether.md#local-fleet-policy) for rollout checks. Add the following fields to **every** device entry, substituting an independently verified revision and your actual suite IDs.

```json
{
  "revision": "0123456789abcdef0123456789abcdef01234567",
  "required_suites": ["integration", "smoke"]
}
```

Restart MCP to load the file. Call `rollout_gate` with `{}`. The tool checks all configured targets. It requires one matching inventory entry, online status, no quarantine, contact in the past 90 seconds, and one unambiguous latest run per required suite for the configured revision. Each must be less than one hour old, with at least one pass, zero failures and zero skips. Missing targets, ambiguous timestamps, future timestamps, wrong revisions and incomplete results block review. Errors are inconclusive. Keep clocks synchronized.

**Treat ready_for_review as advisory.** An agent may summarize blockers and request human review. The tool cannot deploy, approve, rerun tests or change policy. Verify independent CI evidence before releasing. A compromised publisher or gateway can falsify reports. Fingerprint filtering limits inventory selection but cannot attest to a build.

## Data boundary

The relay associates a report with the current authenticated agent connection. Viewer messages cannot publish results. The relay can read this metadata over the TLS-protected connection. Suite IDs, optional commit hashes, timestamps and counts are visible to the gateway and authenticated inventory consumers. The importer omits test names, console output, XML content and stack traces. Keep secrets out of suite IDs. Use HTTPS outside loopback.

## Reproduce the screenshots

Install the Playwright dependencies under `tests/e2e`. Run the following in that directory with Chromium available. The capture test intercepts the API and serves local web assets. It does not contact an enrolled fleet.

```sh
DESQLO_DOCS_CAPTURE=1 DESQLO_E2E_BROWSER_PATH=/usr/bin/chromium npx playwright test dashboard.spec.mjs
```
