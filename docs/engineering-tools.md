# Set up a development machine

Open **Agent → Engineering tools** in the setup wizard. The Linux desktop package also provides a right-click action on Desqlo Agent and the command `desqlo-agent-launcher --tools`. From a checkout or release archive run `python3 scripts/tool_setup.py`. Use Python 3.10+ with Tk on Linux or macOS.

The local scan checks executable names on absolute PATH entries and in `~/.local/bin`. **Choose project** checks for known file names in that folder only. Python projects suggest uv and Ruff, JavaScript projects npm and Prettier, TypeScript projects npm and TypeScript, Rust projects Cargo, and Dockerfiles Docker. The scan runs no detected program and sends no inventory to the gateway. **Detected** says nothing about version, authentication or compatibility.

## Select and review

Select a row and choose **Review install** to see the commands before approving them. The installer uses your account and a private installation directory outside the chosen project. Installed code can still access your account. Check executable paths, package publishers and package manager configuration. Existing launchers are left alone. Use the original manager for upgrades. A failure may leave earlier steps in place.

| Installation option | Tools |
| --- | --- |
| uv tool install from PyPI | Microsoft FreeHand (`freehand-ai`), Ruff |
| npm latest under `~/.local` | Codex, Copilot CLI, OpenCode, Gemini CLI, Prettier, TypeScript |
| Official guide | Git, uv, Node.js with npm, Claude Code, Antigravity CLI, Rust with Cargo, Docker |

Use **Rescan** after external installs. Include `~/.local/bin` in the account's PATH. Complete provider login with each tool separately. Installation does not grant a browser access to your computer. See [Agent Workspace](agent-workspace.md) to configure supervised interactive access.

## Microsoft TokenEconomizer

The installer offers a separate plugin row for each detected client. It checks out [Microsoft TokenEconomizer at 7993da5](https://github.com/microsoft/TokenEconomizer/tree/7993da53b42288263e2837c96707a2fc30f90066) in a unique directory under `~/.local/share/desqlo/tool-installs`. Keep the checkout. This integration uses Git and Python 3.10+. Read the upstream documentation before approving hooks. They process session data and may affect other projects. Review existing plugins first. Desqlo only knows about its own installation records.

| Client | Verification after restarting the client |
| --- | --- |
| Codex | Review hook permissions and use `$tokeneconomizer:status` |
| Claude Code or GitHub Copilot CLI | Use `/tokeneconomizer:status`, then `/tokeneconomizer:toolprune refresh-catalog` |
| OpenCode (experimental) | Send a prompt, then run `~/.tokeneconomizer/bin/te --host opencode status` in the project |
| Antigravity CLI (`agy`, experimental) | Send a prompt, then run `~/.tokeneconomizer/bin/te --host antigravity status` in the project |

**Setup recorded** means installer commands succeeded and the checkout directory remains. Verify activation inside the client. No savings are guaranteed. For updates or removal, follow [Microsoft's plugin guide](https://github.com/microsoft/TokenEconomizer/tree/main/plugin). Uninstalling Desqlo leaves third-party tools and profiles intact.

## Microsoft FreeHand

In a separate disposable VM, install FreeHand using **Engineering tools**, then run `freehand login` in that VM. Keep production credentials, the gateway database and delegate tokens outside it. FreeHand can run commands as its user. Neither folder selection nor the adapter creates a sandbox.

1. Open **Agent → Set up FreeHand**, the Linux desktop action, or `python3 scripts/freehand_task.py --setup`. No enrollment is required.
2. Verify the detected executable or browse for it. Choose a clean project copy and **Save settings**. Only these paths are saved in `~/.config/desqlo-freehand/profile.json`. **Forget settings** removes the profile.
3. Follow the [delegation guide](delegation.md) to transfer a claimed JSON task. **Choose task** and **Copy command** prepare a review command for the VM terminal. With an installed desktop package you can also run `desqlo-freehand --configured /inbox/task.json`.
4. Review the actual bundle, project and executable in the terminal. Enter the full task ID only if they match your request. No task starts on save. Model access may incur costs. Review results before reporting them separately.

The Linux UI tests use a synthetic inventory. Installer tests use stand-ins and do not authenticate to providers or validate live third-party installations.
