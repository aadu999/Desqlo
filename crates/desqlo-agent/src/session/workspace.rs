//! Interactive operator tools. The host selects both executable directory and project.
use super::*;
use portable_pty::CommandBuilder;
use std::path::Path;

const TOOLS: &[(&str, &[&str])] = &[
    ("codex", &["resume", "--last"]),
    ("claude", &["--continue"]),
    ("opencode", &["--continue"]),
    ("copilot", &["--continue"]),
    ("gemini", &["--resume", "latest"]),
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Open {
    pub shell_id: String,
    pub cols: u16,
    pub rows: u16,
    tool: String,
    resume: bool,
    prompt: Option<String>,
}

pub(super) struct Workspace {
    root: PathBuf,
    bin: PathBuf,
}

impl Workspace {
    pub fn local() -> Option<Self> {
        let root = PathBuf::from(std::env::var_os("DESQLO_AGENT_WORKSPACE")?);
        let bin = PathBuf::from(std::env::var_os("DESQLO_AGENT_BIN_DIR")?);
        (root.is_absolute() && bin.is_absolute() && root.is_dir() && bin.is_dir())
            .then_some(Self { root, bin })
    }

    fn executable(&self, name: &str) -> Option<PathBuf> {
        let path = self
            .bin
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        executable(&path).then_some(path)
    }

    pub fn tools(&self) -> Vec<&'static str> {
        TOOLS
            .iter()
            .filter_map(|(name, _)| self.executable(name).map(|_| *name))
            .collect()
    }

    fn command(&self, request: &Open) -> Result<CommandBuilder> {
        let (name, args) = TOOLS
            .iter()
            .find(|(name, _)| *name == request.tool)
            .context("unsupported coding agent")?;
        let path = self.executable(name).context("launcher unavailable")?;
        let mut cmd = CommandBuilder::new(path);
        cmd.cwd(&self.root);
        if let Some(prompt) = &request.prompt {
            if *name != "codex"
                || request.resume
                || prompt.trim().is_empty()
                || prompt.len() > 8192
                || prompt
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
            {
                bail!("invalid Codex task");
            }
            // A single positional argument, never shell syntax or CLI flags.
            cmd.args(["--", prompt.as_str()]);
        } else if request.resume {
            cmd.args(*args);
        }
        Ok(cmd)
    }
}

fn executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    meta.is_file()
}

pub(super) fn launch(
    ctx: &SessionContext,
    shells: &mut ShellManager,
    request: &Open,
) -> Result<()> {
    let workspace = ctx.workspace.as_ref().context("agent workspace disabled")?;
    let cmd = workspace.command(request)?;
    shells.open_command(&request.shell_id, request.cols, request.rows, cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_substituted_commands_and_arguments() {
        let mut packet =
            json!({"shell_id":"a","tool":"../codex","resume":true,"cols":80,"rows":24});
        let request: Open = serde_json::from_value(packet.clone()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace {
            root: dir.path().into(),
            bin: dir.path().into(),
        };
        assert!(workspace.command(&request).is_err());
        packet["tool"] = json!("codex");
        packet["args"] = json!(["extra"]);
        assert!(serde_json::from_value::<Open>(packet).is_err());
        assert!(workspace.tools().is_empty());
    }
}
