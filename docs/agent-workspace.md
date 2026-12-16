# Use coding agents from a browser

From an enrolled machine, select **Connect → Agents**. Choose a tool, then **Start new** or **Resume latest**. Use the message field for single-line prompts. For interactive approvals, shortcuts and menus, focus the terminal directly. You can switch between tools without terminating their sessions. Each tool keeps its own terminal and draft. Close a session before starting another for that tool.

![Agents tab running two synthetic CLI sessions](images/agent-workspace.png)

*The browser test uses local stand-ins for Codex and OpenCode.*

## Start a reviewed task

Select **Aether → Task agent → Start task** or choose **Review on computer** in a dashboard draft. Confirm the destination CLI in the review dialog. The review dialog says whether the host can keep the task running after disconnect. Use **Review handoff** to edit an excerpt before sharing it with another tool. [Review the risks and follow-up priorities](agent-security-review.md).

## Reconnect to a reviewed task in 0.5

1. Use **Aether → Start task**, **Review on computer**, or **Task manager → Review assignments**. Check each destination and the background execution notice. Wait for the computer to confirm the start before closing the browser. Unsent drafts and allocation plans do not run.
2. Leave the computer awake and Desqlo Agent running. Close the browser or disconnect. The host continues to collect output. A CLI waiting for approval stays at its prompt.
3. Return to the same gateway origin in the same browser profile. Sign in, choose **Aether tasks** on the verified device and complete any required MFA. Unlock each additional computer separately. A view-only connection cannot read task history.
4. Select the tool and start time under **Task output**. Use **Agents** to reply to a prompt or **Stop task** to cancel. Closing a finished terminal frees its slot and keeps its result. A zero exit code describes the process, so review the actual output and changes before accepting work.

Each running Agent retains the latest 24 jobs, with the last 256 KiB of terminal bytes for each. Aether shows a terminal snapshot and marks trimmed output. Save important results before stopping or updating Agent. History lives in Agent memory and is lost on Agent exit or host reboot. Browser reconnection never resubmits a task. The host permits one running background job per approved tool. Multi-computer tasks stay on their assigned hosts.

An MFA session can authorize a job lasting up to 24 hours. The session itself still expires after 30 minutes. A timed key-only grant limits the job to its original deadline. Removing or replacing the local operator pin stops running jobs when the agent detects the change. Disconnecting a viewer or quarantining the relay connection alone does not cancel them. Detached descendants and work submitted to external services may outlive a CLI.

Both viewer and Agent need the feature. An older host shows a session-only notice. Ordinary Shell, **Start new** and **Resume latest** keep their existing session-scoped behavior.

## Configure the host

Use a dedicated development account or disposable VM. The agent runs these tools with the account's filesystem, credentials, environment and network permissions. The working directory sets the starting location only. Other operator features include an unrestricted shell. Keep sensitive host resources outside the environment.

1. Install and sign into the desired CLIs as the account running Desqlo. Confirm each runs interactively in the project. Place only approved launchers in a trusted directory outside the repository. On Unix, symbolic links to trusted binaries are supported. On Windows use native executables.
2. [Pin the browser key](aether-guard.md#restrict-a-window-to-one-browser). The Agents tab requires verified proof and a host deadline. Ordinary trusted-operator sessions without a pin still have the Shell tab.
3. Set both absolute paths on the host and start a supervised window. Replace these example paths with your own.

```sh
DESQLO_AGENT_BIN_DIR=/opt/desqlo/tools \
DESQLO_AGENT_WORKSPACE=/srv/projects/example \
DESQLO_HOST_PROFILE=trusted-operator \
DESQLO_OPERATOR_KEY_FILE=/etc/desqlo/operator.json \
DESQLO_OPERATOR_UNTIL="$(( $(date +%s) + 600 ))" \
desqlo-agent run --headless
```

4. Reconnect using the pinned browser. If the tab is missing, check **Operator until**, directory permissions, executable names and the host version. [Fleet discovery](workers.md#find-agent-tools) is optional and independent. Discovery alone never enables the tab.

For multiple trusted directories use `DESQLO_AGENT_BIN_DIRS` with the platform path separator, such as `/opt/tools/bin:/srv/cli/bin`. The single directory is searched first. Limit names with `DESQLO_AGENT_ALLOW=codex,claude,opencode,antigravity`. An empty list permits none. Omitting the list allows all supported launchers in the configured directories. The Antigravity launcher must be `agy`. On Unix keep launcher files and their direct parent directories owned by the agent account or root with group and other write permissions disabled.

Interactive prompt and resume support varies by CLI version. Check [Antigravity](https://antigravity.google/docs/cli/conversations/), [Claude Code](https://code.claude.com/docs/en/cli-reference), [OpenCode](https://opencode.ai/docs/cli/), [Copilot](https://docs.github.com/en/copilot/reference/cli-command-reference) and [Gemini](https://geminicli.com/docs/cli/cli-reference/) before enabling a launcher.

## Conversation history

| Host launcher | Resume latest |
| --- | --- |
| Codex | `codex resume --last` |
| Antigravity | `agy --continue` |
| Claude Code | `claude --continue` |
| OpenCode | `opencode --continue` |
| GitHub Copilot CLI | `copilot --continue` |
| Gemini CLI | `gemini --resume latest` |

The tool chooses the conversation using its own local history and version-specific rules. Check the project and conversation before sending a message. A resume can select history from a different project. **Resume latest** starts a new CLI process. Reopening a running Aether task attaches to its existing process. It stores no central transcript. The CLI may save history or send content to its provider. FreeHand uses [reviewed delegation](delegation.md). GUI-only editors require desktop access.

Disconnect, expiry and key revocation close session terminals. Detached processes and external jobs can survive. Reconnects never relaunch coding tools automatically. Concurrent tools share the configured project, so coordinate writes or use separate isolated hosts. For unattended checks use [isolated workers](workers.md#run-an-offline-worker).
