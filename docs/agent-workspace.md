# Use coding agents from a browser

From an enrolled machine, select **Connect → Agents**. Choose a tool, then **Start new** or **Resume latest**. Use the message field for single-line prompts. For interactive approvals, shortcuts and menus, focus the terminal directly. You can switch between tools without terminating their sessions. Each tool keeps its own terminal and draft. Close a session before starting another for that tool.

![Agents tab running two synthetic CLI sessions](images/agent-workspace.png)

*The browser test uses local stand-ins for Codex and OpenCode.*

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

## Conversation history

| Host launcher | Resume latest |
| --- | --- |
| Codex | `codex resume --last` |
| Claude Code | `claude --continue` |
| OpenCode | `opencode --continue` |
| GitHub Copilot CLI | `copilot --continue` |
| Gemini CLI | `gemini --resume latest` |

The tool chooses the conversation using its own local history and version-specific rules. Check the project and conversation before sending a message. A resume can select history from a different project. Desqlo starts a fresh process and does not attach to existing live terminals. It stores no central transcript. The CLI may save history or send content to its provider. FreeHand uses [reviewed delegation](delegation.md). GUI-only editors require desktop access.

Disconnect, expiry and key revocation close session terminals. Detached processes and external jobs can survive. Reconnects never relaunch coding tools automatically. Concurrent tools share the configured project, so coordinate writes or use separate isolated hosts. For unattended checks use [isolated workers](workers.md#run-an-offline-worker).
