//! Metadata-only discovery. Nothing found here authorizes a launch.
use std::path::{Path, PathBuf};

pub const TOOLS: &[&str] = &[
    "codex",
    "claude",
    "copilot",
    "opencode",
    "freehand",
    "antigravity",
    "gemini",
    "cursor-agent",
    "aider",
    "ollama",
];

pub fn inventory() -> Vec<String> {
    if std::env::var("DESQLO_DISCOVER_AGENTS").as_deref() != Ok("1") {
        return Vec::new();
    }
    local_inventory()
}

pub fn local_inventory() -> Vec<String> {
    let mut dirs = Vec::new();
    if let Some(home) = dirs::home_dir().filter(|p| p.is_absolute()) {
        for suffix in [
            ".local/bin",
            ".opencode/bin",
            ".bun/bin",
            ".npm-global/bin",
            ".cargo/bin",
            "bin",
        ] {
            dirs.push(home.join(suffix));
        }
    }
    for var in ["DESQLO_AGENT_BIN_DIR", "DESQLO_AGENT_BIN_DIRS", "PATH"] {
        if let Some(value) = std::env::var_os(var) {
            dirs.extend(
                std::env::split_paths(&value)
                    .filter(|p| p.is_absolute())
                    .take(64),
            );
        }
    }
    #[cfg(target_os = "macos")]
    dirs.extend(
        [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS",
            "/Applications/Codex.app/Contents/Resources",
        ]
        .map(PathBuf::from),
    );
    dirs.sort();
    dirs.dedup();
    scan(dirs)
}

pub fn executable(path: &Path) -> bool {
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

fn scan(dirs: Vec<PathBuf>) -> Vec<String> {
    let mut tags = vec!["agent-inventory:v1".to_string()];
    for &name in TOOLS {
        let binary = if name == "antigravity" { "agy" } else { name };
        if dirs.iter().any(|dir| {
            executable(&dir.join(binary))
                || (name == "antigravity" && executable(&dir.join("antigravity")))
        }) {
            tags.push(format!("agent-cli:{name}"));
        }
    }
    tags
}

pub fn shared() -> bool {
    matches!(
        std::env::var("DESQLO_DISCOVER_AGENTS").as_deref(),
        Ok("1" | "encrypted")
    )
}

pub async fn session_inventory() -> serde_json::Value {
    let scan = tokio::task::spawn_blocking(|| {
        let names: Vec<_> = local_inventory()
            .into_iter()
            .filter_map(|tag| tag.strip_prefix("agent-cli:").map(str::to_owned))
            .collect();
        serde_json::json!(names)
    });
    match tokio::time::timeout(std::time::Duration::from_secs(2), scan).await {
        Ok(Ok(names)) => names,
        _ => serde_json::Value::Null,
    }
}

#[test]
#[cfg(unix)]
fn only_known_executable_files_once() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for name in [
        "codex",
        "unknown",
        "claude",
        "agy",
        "antigravity",
        "opencode",
    ] {
        let file = dir.join(name);
        std::fs::write(&file, b"not a program").unwrap();
        std::fs::set_permissions(
            file,
            std::fs::Permissions::from_mode(if name == "claude" { 0o600 } else { 0o700 }),
        )
        .unwrap();
    }
    std::fs::create_dir(dir.join("freehand")).unwrap();
    assert_eq!(
        scan(vec![dir.into(), dir.into()]),
        [
            "agent-inventory:v1",
            "agent-cli:codex",
            "agent-cli:opencode",
            "agent-cli:antigravity"
        ]
    );
    std::fs::remove_file(dir.join("antigravity")).unwrap();
    assert!(scan(vec![dir.into()]).contains(&"agent-cli:antigravity".into()));
}
