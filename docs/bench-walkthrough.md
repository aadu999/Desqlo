# Rehearse a failed hardware test

An overnight integration test failed on Pi A after a fixture change. Pi B passed a different build. Would you roll back, replace the fixture or ask CI for one more result? Use this exercise to see what the evidence supports.

The development checkout runs an isolated gateway and two headless observer Agents on one computer. Pi A and Pi B are simulated benches. The JUnit reports are synthetic. The exercise needs neither a working lab nor a provider account. Allow a few minutes for the first build. Keep the drill on loopback.

## Start a practice session

From the repository root with a Rust toolchain, Python 3.11+ and the platform build prerequisites installed, run the following commands in a terminal.

```sh
cargo build --locked -p desqlo-server -p desqlo-agent
python3 scripts/bench_drill.py --bin-dir "${CARGO_TARGET_DIR:-target}/debug"
```

Use the printed localhost URL and disposable password in a **private browser window on that computer**. Leave the terminal open. Do not use a saved account, a live gateway or a tunnel. For a phone-sized rehearsal set the browser's responsive viewport to 390 × 844. This does not test mobile Safari or a cellular connection.

1. Open **Track recovery** for Pi A, suite E. Read the receipt time and the failing revision. Under **Why this check?**, find the two builds. X failed on A and Y passed on B. The build and the bench both changed. Before drawing a conclusion, check the test selection, runner and fixture in your CI system. Desqlo cannot infer them from counts.
2. Type `crosscheck` in the terminal. Wait for confirmation, then choose **Refresh evidence**. Pi B now passes X. Compare the two bench configurations. The missing comparison is now build Y on A. A pass on the peer cannot confirm a repair on Pi A.
3. For the exercise, assume the operator found and reseated a loose fixture. Enter “Reseated fixture, rerun E on Pi A” under **Corrective action**. Keep the full revision X. Choose **Record action** once. In a real lab the operator would use the existing pipeline to rerun the job. The drill only publishes sample results.
4. Enter the following terminal commands **one at a time**. Wait for confirmation and choose **Refresh evidence** after each.

| Terminal input | What the dashboard should show |
| --- | --- |
| `stale` | **Inconclusive**. Ten tests passed, but the report predates the action. |
| `mismatch` | **Mismatch**. The right bench ran the wrong build. |
| `matched` | Choose **Check latest run** to record **Matched passing report**. Inspect the original failure and the linked rerun. |

Reload the browser. Confirm one recorded action and the same matched report. Equal counts cannot establish that the same tests ran or that the fixture caused the failure. Type `quit` in the terminal and close the private window. The temporary gateway, Agents and drill data are discarded. Start a new session to repeat the exercise.

For a terminal-only check, add `--smoke` to the Python command. This verifies report delivery without printing a login. It does not exercise the owner decision or recovery check.

## Run a fair walkthrough

Ask a consenting operator to reconstruct their last real failure using their existing tools. Agree how to recognize a correct next check before timing. Start when the failure becomes visible and stop when the operator chooses a specific next step. Record their decision even when wrong. Measure setup and support separately. Repeat with comparable evidence in Desqlo. Alternate the order across operators to reduce the effect of seeing a case twice.

Use `tests/fixtures/pilot-scorecard.json` for **synthetic practice only**. Keep actual observations in a private file outside the repository. The reader does not collect product telemetry.

```sh
python3 scripts/pilot_scorecard.py tests/fixtures/pilot-scorecard.json
```

The sample contains two paired cases and one unpaired manual observation. Only one pair made a correct decision in both workflows. That pair is the only valid timing comparison for time saved on a correct decision. No sample number measures user performance.

Each JSON object in the array describes one attempt. Use aliases rather than real names, machine identifiers, notes, tokens or logs.

| Fields | Meaning |
| --- | --- |
| `operator`, `case` | Case-sensitive aliases with up to 32 ASCII letters, digits, underscores or hyphens. Keep the same aliases across paired attempts. |
| `workflow` | `usual` for the operator's tools, `manual` for Desqlo with models off. Reserve `review` and `challenge` for separately approved one- and two-analyst trials. |
| `seconds`, `setup_seconds`, `support_seconds` | Whole seconds to a decision, initial setup and support. |
| `correct`, `false_recovery` | JSON booleans. Did the decision meet the agreed criteria? Was recovery incorrectly confirmed? |
| `cost_cents`, `latency_ms` | Optional whole numbers for model trials only. Leave unknown measurements out. |

Keep a separate private record of abandoned attempts, prerequisites, confidence, payment and actual repeat use within 14 days. Never turn an abandoned attempt into a zero-second success. See the [physical drill and pilot gates](incident-pilot.md#demonstration-and-acceptance). A physical cellular run requires a separately authorized disposable environment.
