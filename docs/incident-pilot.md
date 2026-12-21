# Triage a failing bench from a phone

**Pilot scope** · One operator, two customer-owned test benches, one existing CI pipeline. Use observer Agents and an authenticated gateway. The owner records a decision and checks the resulting report. Desqlo never starts a rerun in this flow.

Try the [disposable two-bench drill](bench-walkthrough.md) first. It includes a local scorecard for comparing your current workflow with Desqlo.

For an active failed suite, [preview a redacted Aether evidence review](incident-ai.md) before sharing any reports with model workers.

## Walkthrough

1. Follow [Publish test results](command-center.md#publish-test-results) on both benches. Use the full tested Git revision and an accurate clock. The XML modification time is the reported finish time. Copying a file can change that time. Keep a stable suite name and publish through the existing pipeline.
2. Open the failed suite from the dashboard. Compare the device, revision, original counts, receipt time and suggested next check. Expand the evidence to inspect the specific report. An offline badge describes connectivity. An ended alert can just mean that a snapshot no longer includes that suite.
3. If Pi A fails on revision X and Pi B passes on Y, first confirm runner, fixture and test selection yourself. If comparable, use CI to run X on B. A different outcome helps choose what to investigate. Neither the comparison nor a model can establish a cause.
4. Describe the corrective action without secrets. Confirm the expected full revision for the rerun on Pi A. Choose **Record action** before starting the rerun. This is the owner's decision. Keep the browser tab or reopen the exact incident from history.
5. Run the suite on Pi A through CI. Choose **Refresh evidence**, then **Check latest run**. Desqlo checks the latest evidence again on the gateway. Returning to the tab or reloading does not submit another action.

| Display | Meaning | Operator check |
|---|---|---|
| Inconclusive | No confirmed match. Evidence can be missing, ambiguous, too old, future-dated, awaiting a manual check or received before the action. | Read the reason. Check clock sync and publisher health. A restored older record can lack receipt evidence. |
| Mismatch | A fresh report disagrees with the expected revision or required counts. | Verify the CI target and test configuration. Run the intended check again. |
| Matched passing report | A distinct summary from the expected device and suite was checked against the recorded action and commit. All expected tests by count passed with zero skips. | Check the underlying jobs before signing off. A match cannot attest to test identities, hardware, honest reporting or root cause. |
| Dismissed | The operator closed the check without confirming a passing report. | Preserve the reason in the lab's existing investigation log. |

The gateway can read report metadata and the recovery note. It stores the opening failure separately from the evidence reviewed when the owner recorded the action. Report IDs identify equal summary content on one device. Two identical runs in the same second cannot be distinguished. The latest snapshot holds 20 reports per device. Bounded receipt history and retained cases can outlive that snapshot. While a receipt is retained, replaying a failure first received during an open incident does not count as another opening after clearance. For incidents cleared before upgrade, only receipt times strictly between opening and clearance can safely be attributed by time. Never send logs, credentials or desktop data to the publisher. See the [contract](incident-contract.md).

## Demonstration and acceptance

Run the normal browser suite with `tests/e2e/run.sh` on a development machine. For a recorded synthetic walkthrough with Playwright's local video encoder available, use `DESQLO_INCIDENT_DEMO=1 tests/e2e/run.sh incident-stack.spec.mjs`. This uses a phone-sized Chromium viewport and actual loopback processes. The test publishes a duplicate failure, records one action, restarts the gateway, rejects a pre-action pass and a wrong revision, then links the matching rerun. The results directory contains the recording and stills. The browsers, device names and test results are synthetic.

A physical drill is a separate gate. With an authorized disposable Pi and iPhone, time the following operator steps over cellular. Open a failed bench, explain the missing cross-check, record the intended repair, inspect an old pass that remains pending, and verify a fresh rerun. Log any misleading state, network outage or repeat action. Do not use a customer device, assume a carrier route works, or mark the gate passed from Chromium emulation.

## Operator study

Recruit five hardware QA operators with one replayable failure class, for example an inconsistent peripheral enumeration test after a firmware change. Require a disposable fixture, a known regression and a control revision. Verify the fixture and test list outside Desqlo. Compare the operator's existing process with the manual workflow first. Offer the same scoped paid setup to each participant. A $250 setup price is an experiment. Look for two teams that both pay and use the workflow again within 14 days.

Keep a private consented ledger outside the repository. Record participant alias, case, workflow, setup minutes, seconds to the first correct next action, correct decision yes/no, false recovery yes/no, operator confidence, interruptions, support time, actual payment and return date. Report medians and the numerator and denominator for each decision metric. Exclude no observations silently.

**Later comparison** · Only after approval, test the same redacted cases with one analyst plus review and two analysts plus review. Record latency, claim estimates, actual spend where available, changed decisions and regressions. The pilot requires no provider and never submits evidence to one automatically. Separate registered model workers use the existing [mission policy](model-workflows.md). Do not grant them device access. Structured evidence references and provider-side independence remain outside this pilot.
