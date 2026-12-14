"""Generate native profiles and prepare isolated parallel Git worktrees. Python 3.11+."""
import argparse
import json
from pathlib import Path
import re
import subprocess
import tomllib

ROOT = Path(__file__).resolve().parents[1]
ROLES = {
    "relay": (
        "Rust relay engineer for authentication, session revocation and backpressure.",
        "crates/desqlo-server",
        "Trace admission through live teardown. Check idle and stalled peers, matching versus unrelated sessions, origin handling and database failure. Bound queue sizes and timeouts. Keep opaque payloads out of logs.",
        "cargo test --locked -p desqlo-server",
    ),
    "host": (
        "Endpoint engineer for local authorization, desktop leases and process lifecycle.",
        "crates/desqlo-agent",
        "Trace each channel to the OS effect. Keep observer as the default. Test revoked leases, cancellation during dispatch and cleanup under disconnect. Identify any blocking work that can survive session closure.",
        "cargo test --locked -p desqlo-agent --no-default-features",
    ),
    "autonomy": (
        "Agent execution engineer for MCP tools, device trust, task budgets and approvals.",
        "crates/aether-mcp and crates/aether-state",
        "Treat observations and tool arguments as untrusted. Derive permissions from the operation. Test denied state transitions, cross-task substitution, retry behavior and device pin conflicts. Keep approval authority outside the model.",
        "cargo test --locked -p aether-mcp -p aether-state",
    ),
    "stream": (
        "Streaming engineer for the tile codec, visual cache and reproducible benchmarks.",
        "crates/aether-visual and crates/aether-bench",
        "Bound dimensions, decoded bytes and dependency depth before allocation. Check cache isolation and exact convergence. Compare identical locked workloads on the same hardware and report bytes, latency and quality separately.",
        "cargo test --locked -p aether-visual -p aether-bench",
    ),
    "viewer": (
        "Browser engineer for encrypted sessions, accessible controls and mobile interaction.",
        "web, tests/web and tests/e2e",
        "Keep controls consistent with host capabilities. Clear stale state on disconnect. Verify keyboard navigation, touch input, denied actions and host acknowledgements. Preserve CSP and avoid remote resources.",
        "node --test tests/web/*.test.mjs",
    ),
    "review": (
        "Read-only integration reviewer for protocol compatibility, safety and release evidence.",
        "read-only across the repository",
        "Inspect the combined diff for mismatched wire schemas, authority changes, missing denial paths and unsupported performance claims. Report severity, file and line, evidence, and the smallest regression test. Do not edit or execute project code.",
        "Review the supplied test evidence and identify unverified claims.",
    ),
}
LANES = {"codex": "host", "copilot": "relay", "antigravity": "viewer", "opencode": "autonomy"}


SKILLS = ("desqlo-setup", "desqlo-mission-recovery", "desqlo-ubuntu")


def profiles():
    for name in SKILLS:
        source = ROOT / ".agents/skills" / name / "SKILL.md"
        text = source.read_text(encoding="utf-8")
        if not text.startswith(f"---\nname: {name}\ndescription: "):
            raise SystemExit(f"Invalid skill header in {source}")
        for client in (".github", ".opencode", ".agent"):
            yield ROOT / client / "skills" / name / "SKILL.md", text

    for role, (description, scope, guidance, test) in ROLES.items():
        name = f"desqlo-{role}"
        review = role == "review"
        check = test if review else f"Run {test} and report any checks you could not run."
        prompt = (
            f"Read AGENTS.md and docs/parallel-engineering.md. Your scope is {scope}. "
            "Confirm the assigned task, branch and base before work. Leave shared contracts to the integrator. "
            "Keep credentials, private logs and live machines out of tests. Use synthetic fixtures only. "
            "Never publish, merge, sign or deploy without explicit owner authorization.\n\n"
            f"{guidance}\n\n{check} Return a handoff with scope, changed paths, evidence, risks and dependencies."
        )
        codex = dict(name=name.replace("-", "_"), description=description,
                     developer_instructions=prompt, sandbox_mode="read-only" if review else "workspace-write")
        data = "".join(f"{key} = {json.dumps(value)}\n" for key, value in codex.items())
        assert tomllib.loads(data) == codex
        yield ROOT / f".codex/agents/{name}.toml", data
        profiles_md = {
            f".github/agents/{name}.agent.md": dict(
                name=name, description=description,
                tools=["read", "search"] + ([] if review else ["edit", "execute"])),
            f".opencode/agents/{name}.md": dict(
                description=description, mode="subagent",
                permission=dict(edit="deny" if review else "allow",
                                bash="deny" if review else "ask", task="deny")),
            f".agents/agents/{name}.md": dict(
                name=name, description=description, mainAgent=True, subagent=True,
                commandExecutionPolicy="off" if review else "sandbox",
                tools=["read_file"] + ([] if review else ["edit_file", "write_file", "run_command"])),
        }
        for path, fields in profiles_md.items():
            header = "".join(f"{key}: {json.dumps(value)}\n" for key, value in fields.items())
            yield ROOT / path, f"---\n{header}---\n\n{prompt}\n"


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def worktrees(batch, apply):
    if not re.fullmatch(r"[a-z][a-z0-9-]{0,39}", batch):
        raise SystemExit("Use a short lowercase batch name starting with a letter.")
    base = git("rev-parse", "HEAD")
    if git("status", "--porcelain"):
        raise SystemExit("Commit or set aside pending work before choosing the common base.")
    plan = []
    for tool, role in LANES.items():
        branch = f"parallel/{batch}/{tool}-{role}"
        path = ROOT.parent / f"{ROOT.name}-{batch}-{tool}"
        if path.exists() or path.is_symlink() or git("branch", "--list", branch):
            raise SystemExit(f"Existing worktree path or branch for {tool}. Choose a fresh batch.")
        plan.append((tool, role, branch, path))
    print("Base", base)
    for tool, role, branch, path in plan:
        print(tool, role, branch, path)
        if apply:
            subprocess.run(["git", "worktree", "add", "-b", branch, str(path), base],
                           cwd=ROOT, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    options = parser.add_mutually_exclusive_group(required=True)
    options.add_argument("--generate", action="store_true")
    options.add_argument("--check", action="store_true")
    options.add_argument("--worktrees", metavar="BATCH")
    parser.add_argument("--apply", action="store_true")
    args = parser.parse_args()
    if args.apply and not args.worktrees:
        parser.error("--apply requires --worktrees")
    if args.worktrees:
        worktrees(args.worktrees, args.apply)
        return
    for path, data in profiles():
        if args.generate:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(data, encoding="utf-8")
        elif not path.exists() or path.read_text(encoding="utf-8") != data:
            raise SystemExit(f"Missing or outdated profile {path.relative_to(ROOT)}")
    print(f"Verified {len(ROLES)} roles and {len(SKILLS)} skills across four clients.")


if __name__ == "__main__":
    main()
