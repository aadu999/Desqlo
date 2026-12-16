//! Only the pinned operator dispatcher constructs this per-session launcher snapshot.
use super::*;
use portable_pty::CommandBuilder;
use std::path::Path;

const TOOLS: &[(&str, &[&str])] = &[
    ("codex", &["resume", "--last"]),
    ("claude", &["--continue"]),
    ("opencode", &["--continue"]),
    ("antigravity", &["--continue"]),
    ("copilot", &["--continue"]),
    ("gemini", &["--resume", "latest"]),
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Open {
    pub shell_id: String,
    pub cols: u16,
    pub rows: u16,
    pub(super) tool: String,
    resume: bool,
    pub(super) prompt: Option<String>,
}

#[derive(PartialEq)]
struct Launcher {
    name: &'static str,
    link: PathBuf,
    target: PathBuf,
    modified: std::time::SystemTime,
    size: u64,
    #[cfg(unix)]
    identity: (u64, u64),
}

fn safe_mode(meta: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no preconditions.
        let uid = unsafe { libc::geteuid() };
        (meta.uid() == 0 || meta.uid() == uid) && meta.mode() & 0o022 == 0
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        true
    }
}

impl Launcher {
    fn resolve(name: &'static str, link: PathBuf, root: &Path) -> Option<Self> {
        let target = link.canonicalize().ok()?;
        let meta = target.metadata().ok()?;
        if target.starts_with(root)
            || !safe_mode(&meta)
            || !crate::discovery::executable(&target)
            || !safe_mode(&link.parent()?.metadata().ok()?)
            || !safe_mode(&target.parent()?.metadata().ok()?)
        {
            return None;
        }
        #[cfg(unix)]
        let identity = {
            use std::os::unix::fs::MetadataExt;
            (meta.dev(), meta.ino())
        };
        Some(Self {
            name,
            link,
            target,
            modified: meta.modified().ok()?,
            size: meta.len(),
            #[cfg(unix)]
            identity,
        })
    }
}

pub(super) struct Workspace {
    pub(super) root: PathBuf,
    launchers: Vec<Launcher>,
}

impl Workspace {
    pub fn local() -> Option<Self> {
        let root = PathBuf::from(std::env::var_os("DESQLO_AGENT_WORKSPACE")?);
        let mut dirs: Vec<_> = std::env::var_os("DESQLO_AGENT_BIN_DIR")
            .map(PathBuf::from)
            .into_iter()
            .collect();
        if let Some(paths) = std::env::var_os("DESQLO_AGENT_BIN_DIRS") {
            dirs.extend(std::env::split_paths(&paths).take(16));
        }
        let allow =
            std::env::var_os("DESQLO_AGENT_ALLOW").map(|s| s.to_string_lossy().into_owned());
        Self::from_dirs(root, dirs, allow.as_deref())
    }

    pub(super) fn from_dirs(
        root: PathBuf,
        dirs: Vec<PathBuf>,
        allow: Option<&str>,
    ) -> Option<Self> {
        if !root.is_absolute() || !root.is_dir() {
            return None;
        }
        let root = root.canonicalize().ok()?;
        let bins: Vec<_> = dirs
            .into_iter()
            .filter(|p| p.is_absolute() && p.is_dir())
            .filter_map(|p| p.canonicalize().ok())
            .filter(|p| !p.starts_with(&root))
            .collect();
        if bins.is_empty() {
            return None;
        }
        let mut launchers = Vec::new();
        for &(name, _) in TOOLS {
            if allow.is_some_and(|list| !list.split(',').any(|s| s.trim() == name)) {
                continue;
            }
            let exe = if name == "antigravity" { "agy" } else { name };
            for bin in &bins {
                let link = bin.join(format!("{exe}{}", std::env::consts::EXE_SUFFIX));
                if let Some(entry) = Launcher::resolve(name, link, &root) {
                    launchers.push(entry);
                    break;
                }
            }
        }
        Some(Self { root, launchers })
    }

    pub fn tools(&self) -> Vec<&'static str> {
        self.launchers.iter().map(|a| a.name).collect()
    }

    pub(super) fn command(&self, request: &Open) -> Result<CommandBuilder> {
        let entry = self
            .launchers
            .iter()
            .find(|e| e.name == request.tool)
            .context("coding agent not authorized")?;
        if self.root.canonicalize().ok().as_ref() != Some(&self.root)
            || Launcher::resolve(entry.name, entry.link.clone(), &self.root).as_ref() != Some(entry)
        {
            bail!("launcher or project changed; reconnect after local review");
        }
        let mut cmd = CommandBuilder::new(&entry.target);
        cmd.cwd(&self.root);
        if let Some(prompt) = &request.prompt {
            if request.resume
                || prompt.trim().is_empty()
                || prompt.len() > 8192
                || prompt
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
            {
                bail!("invalid agent task");
            }
            // Separate data from options, including prompts starting with a dash.
            match entry.name {
                "codex" | "claude" => cmd.args(["--", prompt.as_str()]),
                "opencode" => cmd.arg(format!("--prompt={prompt}")),
                "copilot" => cmd.arg(format!("--interactive={prompt}")),
                "antigravity" | "gemini" => cmd.arg(format!("--prompt-interactive={prompt}")),
                _ => bail!("unsupported task"),
            }
        } else if request.resume {
            let (_, args) = TOOLS
                .iter()
                .find(|(name, _)| *name == entry.name)
                .context("resume unsupported")?;
            cmd.args(*args);
        }
        Ok(cmd)
    }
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    #[test]
    fn approval_is_per_tool_and_rechecked_before_spawn() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        let bin = tmp.path().join("bin");
        for dir in [&bin, &project] {
            std::fs::create_dir(dir).unwrap();
        }
        for name in ["agy", "claude", "opencode", "codex"] {
            let path = bin.join(name);
            std::fs::write(&path, "fixture").unwrap();
            std::fs::set_permissions(
                &path,
                std::fs::Permissions::from_mode(if name == "claude" { 0o777 } else { 0o700 }),
            )
            .unwrap();
        }
        let w = Workspace::from_dirs(
            project.clone(),
            vec![bin.clone()],
            Some("antigravity,claude,opencode"),
        )
        .unwrap();
        assert_eq!(w.tools(), ["opencode", "antigravity"]);
        let mut packet = json!({"shell_id":"a","tool":"antigravity","resume":false,"cols":80,"rows":24,"prompt":"--help"});
        let req = |v: &serde_json::Value| serde_json::from_value::<Open>(v.clone()).unwrap();
        assert!(w.command(&req(&packet)).is_ok());
        let agy = bin.join("agy");
        std::fs::remove_file(&agy).unwrap();
        symlink(bin.join("codex"), agy).unwrap();
        assert!(w.command(&req(&packet)).is_err());
        for tool in ["../opencode", "codex", "unknown"] {
            packet["tool"] = json!(tool);
            assert!(w.command(&req(&packet)).is_err());
        }
        packet["tool"] = json!("opencode");
        packet["resume"] = json!(true);
        assert!(w.command(&req(&packet)).is_err());
        packet["args"] = json!(["extra"]);
        assert!(serde_json::from_value::<Open>(packet).is_err());
        assert!(Workspace::from_dirs(project.clone(), vec![project], None).is_none());
    }
}
