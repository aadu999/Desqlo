//! Inspect only known launcher names in absolute PATH directories. Never run a probe.
use std::path::PathBuf;

const TOOLS: &[&str] = &[
    "codex",
    "claude",
    "copilot",
    "opencode",
    "freehand",
    "antigravity",
    "gemini",
];

pub fn inventory() -> Vec<String> {
    if std::env::var("DESQLO_DISCOVER_AGENTS").as_deref() != Ok("1") {
        return Vec::new();
    }
    local_inventory()
}

pub fn local_inventory() -> Vec<String> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    scan(
        std::env::split_paths(&path)
            .filter(|p| p.is_absolute())
            .take(64)
            .collect(),
    )
}

fn scan(dirs: Vec<PathBuf>) -> Vec<String> {
    let mut tags = vec!["agent-inventory:v1".to_string()];
    for name in TOOLS {
        if dirs.iter().any(|dir| {
            let Ok(meta) = dir.join(name).metadata() else {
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
        }) {
            tags.push(format!("agent-cli:{name}"));
        }
    }
    tags
}

#[test]
#[cfg(unix)]
fn only_known_executable_files_once() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for name in ["codex", "unknown", "claude"] {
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
        ["agent-inventory:v1", "agent-cli:codex"]
    );
}
