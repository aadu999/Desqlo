use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::action::{ActionCapability, ActionOperation, ActionRequest};

/// Governance verdict returned by [`ExecutionPolicy::evaluate`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum PolicyVerdict {
    Allow,
    RequireApproval { reason: String },
    Deny { reason: String },
}

/// Host-side execution policy evaluated before every action reaches the runtime.
///
/// Default construction produces a permissive-with-safety-rules policy:
/// all capabilities allowed, unrestricted filesystem roots,
/// common destructive shell prefixes blocked, destructive approval required.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionPolicy {
    pub allowed_capabilities: Vec<ActionCapability>,
    pub allowed_roots: Vec<PathBuf>,
    pub blocked_command_prefixes: Vec<String>,
    pub require_approval_for_destructive: bool,
}

impl Default for ExecutionPolicy {
    fn default() -> Self {
        Self {
            allowed_capabilities: vec![
                ActionCapability::DesktopObserve,
                ActionCapability::DesktopInput,
                ActionCapability::SemanticObserve,
                ActionCapability::SemanticAction,
                ActionCapability::TerminalExecute,
                ActionCapability::FileRead,
                ActionCapability::FileWrite,
                ActionCapability::FileDelete,
                ActionCapability::ClipboardSet,
            ],
            allowed_roots: Vec::new(),
            blocked_command_prefixes: vec![
                "rm -rf /".to_string(),
                "mkfs".to_string(),
                "dd if=".to_string(),
                ":(){ :|:& };:".to_string(),
                "shutdown".to_string(),
                "reboot".to_string(),
            ],
            require_approval_for_destructive: true,
        }
    }
}

impl ExecutionPolicy {
    /// Evaluate an action request against this policy.
    pub fn evaluate(&self, req: &ActionRequest) -> PolicyVerdict {
        let required = match req.operation {
            ActionOperation::ObserveSnapshot => ActionCapability::SemanticObserve,
            ActionOperation::ObserveRegion { .. } => ActionCapability::DesktopObserve,
            ActionOperation::FocusWindow { .. }
            | ActionOperation::InvokeElement { .. }
            | ActionOperation::InvokeSemanticElement { .. } => ActionCapability::SemanticAction,
            ActionOperation::ClickRectCenter { .. } | ActionOperation::TypeText { .. } => {
                ActionCapability::DesktopInput
            }
            ActionOperation::TerminalCommand { .. } => ActionCapability::TerminalExecute,
        };
        if req.capability != required {
            return PolicyVerdict::Deny {
                reason: format!("operation requires {required:?}"),
            };
        }
        if !self.allowed_capabilities.contains(&required) {
            return PolicyVerdict::Deny {
                reason: format!("capability {:?} not in allowed set", req.capability),
            };
        }

        if let ActionOperation::TerminalCommand { command, .. } = &req.operation {
            let trimmed = command.trim();
            for prefix in &self.blocked_command_prefixes {
                if trimmed.starts_with(prefix.as_str()) {
                    return PolicyVerdict::Deny {
                        reason: format!("command blocked by prefix rule: '{prefix}'"),
                    };
                }
            }
            if self.require_approval_for_destructive && is_destructive_command(trimmed) {
                return PolicyVerdict::RequireApproval {
                    reason: "destructive command requires approval".into(),
                };
            }
        }

        PolicyVerdict::Allow
    }

    /// Check whether a filesystem path falls within the allowed roots.
    ///
    /// Returns `Ok(canonical)` if the path is within bounds, or `Err(reason)` if
    /// not. An empty `allowed_roots` list permits all paths.
    pub fn check_path(&self, path: &str) -> Result<PathBuf, String> {
        let expanded = shellexpand_tilde(path);
        let canonical = canonicalize_best_effort(&expanded);

        if self.allowed_roots.is_empty() {
            return Ok(canonical);
        }

        for root in &self.allowed_roots {
            let canon_root = canonicalize_best_effort(&root.to_string_lossy());
            if canonical.starts_with(&canon_root) {
                return Ok(canonical);
            }
        }

        Err(format!(
            "path '{}' is outside allowed roots: {:?}",
            canonical.display(),
            self.allowed_roots
        ))
    }
}

fn is_destructive_command(cmd: &str) -> bool {
    let lower = cmd.to_ascii_lowercase();
    let destructive_patterns = [
        "rm -rf",
        "rm -r ",
        "rmdir",
        "drop database",
        "drop table",
        "truncate table",
        "format ",
        "fdisk",
        "mkfs",
    ];
    destructive_patterns.iter().any(|p| lower.contains(p))
}

fn shellexpand_tilde(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return format!("{}/{rest}", home.display());
    }
    path.to_string()
}

fn canonicalize_best_effort(path: &str) -> PathBuf {
    let p = Path::new(path);
    std::fs::canonicalize(p).unwrap_or_else(|_| {
        // Resolve existing parents of a new file (e.g. macOS /tmp -> /private/tmp).
        let (mut result, suffix) = p
            .ancestors()
            .skip(1)
            .find_map(|parent| {
                Some((
                    std::fs::canonicalize(parent).ok()?,
                    p.strip_prefix(parent).ok()?,
                ))
            })
            .unwrap_or_else(|| (PathBuf::new(), p));
        for component in suffix.components() {
            match component {
                std::path::Component::ParentDir => {
                    result.pop();
                }
                std::path::Component::CurDir => {}
                other => result.push(other),
            }
        }
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_policy_allows_observe() {
        let policy = ExecutionPolicy::default();
        let req = ActionRequest {
            action_id: "a1".into(),
            principal_id: "agent".into(),
            session_id: "s1".into(),
            task_id: None,
            expected_revision: None,
            preconditions: vec![],
            capability: ActionCapability::SemanticObserve,
            operation: ActionOperation::ObserveSnapshot,
            idempotency_key: "k1".into(),
            timeout_ms: 1000,
        };
        assert_eq!(policy.evaluate(&req), PolicyVerdict::Allow);
        let mut mislabeled = req;
        mislabeled.operation = ActionOperation::TypeText {
            text: "example".into(),
        };
        assert!(matches!(
            policy.evaluate(&mislabeled),
            PolicyVerdict::Deny { .. }
        ));
    }

    #[test]
    fn blocked_prefix_denies_command() {
        let policy = ExecutionPolicy::default();
        let req = ActionRequest {
            action_id: "a1".into(),
            principal_id: "agent".into(),
            session_id: "s1".into(),
            task_id: None,
            expected_revision: None,
            preconditions: vec![],
            capability: ActionCapability::TerminalExecute,
            operation: ActionOperation::TerminalCommand {
                shell_id: "sh-1".into(),
                command: "rm -rf / --no-preserve-root".into(),
            },
            idempotency_key: "k1".into(),
            timeout_ms: 1000,
        };
        assert!(matches!(policy.evaluate(&req), PolicyVerdict::Deny { .. }));
    }
}
