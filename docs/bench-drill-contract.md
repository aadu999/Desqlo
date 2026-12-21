# Bench drill contract

Use the existing incident, recovery and report interfaces. This sprint targets the first lab walkthrough, with manual CI and Model Off. No change to gateway, worker, desktop, authorization or provider interfaces. No telemetry or network access outside loopback. Do not call the drill a physical hardware test.

## Disposable bench simulation

Run `python3 scripts/bench_drill.py --bin-dir PATH` with the directory containing desqlo-server and desqlo-agent. Use a fresh temporary HOME, database, observer configs and an ephemeral loopback port. Never read a running installation's settings, discover real tools or contact a real CI runner. Print the local URL and a disposable password for the local operator in interactive mode only. Never print enrollment tokens. Use a single fixed, synthetic two-bench case through the existing JUnit publisher. Pi A fails suite E on X, Pi B passes E on Y. Full synthetic revisions and counts come from tests/fixtures/incident.json. The operator uses the actual dashboard to record and check.

Support exact stdin commands `crosscheck` (B passes X), `stale` (A passes X with a time before the action but after the failure), `mismatch` (A passes Y), `matched` (A passes X), and `quit`. No arbitrary shell commands. Wait for the dashboard between steps. Ensure consecutive fresh reports have distinct times. Clean up on exit, EOF or interruption. Provide a noninteractive `--smoke` mode with no password output to check two observers, reports and cleanup. Tests never target installed services. No real hardware, no permanent pairing.

## Phone walkthrough

Show the proposed cross-check with a compact expandable explanation of which combinations have evidence, what a pass or failure could distinguish and what remains unknown. Use the existing comparison logic. Preserve conflict, missing-data, offline and stale states. Keep the manual decision and check prominent. No new network requests or mutations. Use the shared fixture at phone width and verify keyboard access.

## Private pilot scorecard

Run `python3 scripts/pilot_scorecard.py FILE.json` on a consented local JSON array. One row per operator, case and workflow. Required keys are operator and case (opaque short aliases), workflow (usual, manual, review or challenge), seconds (time to decision), correct and false_recovery (booleans), setup_seconds and support_seconds. Optional cost_cents and latency_ms apply to model workflows. Use nonnegative integers for measurements. Reject invalid, unknown, duplicated or missing required data. Never include identifiers in output. No collection from the dashboard. Include total observations, correct and false confirmations with denominators, median setup and support, paired decision times and correctness for each workflow against usual, and changes for better or worse. Report unmatched cases and missing costs separately. Synthetic results are for testing only. Track payment and repeat use separately with consent.
