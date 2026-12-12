use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::graph::{EnvironmentSnapshot, Provenance, Rect};

/// Capability category required by an [`ActionRequest`] before host execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionCapability {
    DesktopObserve,
    DesktopInput,
    SemanticObserve,
    SemanticAction,
    TerminalExecute,
    FileRead,
    FileWrite,
    FileDelete,
    ClipboardSet,
}

/// Pre-execution guard evaluated against the host [`EnvironmentSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Precondition {
    RevisionExact { revision: u64 },
    FocusedWindowId { window_id: String },
    ElementEnabled { window_id: String, node_id: String },
}

/// Structured host operation executed by the Aether runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ActionOperation {
    ObserveSnapshot,
    /// Captures a bounded pixel region of `display_idx` as a lossless WebP artifact
    /// without streaming the full screen.
    ObserveRegion {
        display_idx: u32,
        bounds: Rect,
    },
    FocusWindow {
        window_id: String,
    },
    InvokeElement {
        window_id: String,
        node_id: String,
        action: String,
    },
    InvokeSemanticElement {
        node_id: String,
        action: String,
    },
    ClickRectCenter {
        display_idx: u32,
        bounds: Rect,
    },
    TypeText {
        text: String,
    },
    TerminalCommand {
        shell_id: String,
        command: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionRequest {
    pub action_id: String,
    pub principal_id: String,
    pub session_id: String,
    pub task_id: Option<String>,
    pub expected_revision: Option<u64>,
    #[serde(default)]
    pub preconditions: Vec<Precondition>,
    pub capability: ActionCapability,
    pub operation: ActionOperation,
    pub idempotency_key: String,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionStatus {
    Succeeded,
    PreconditionFailed,
    Unauthorized,
    LeaseDenied,
    Rejected,
    Failed,
    TimedOut,
    OutcomeUnknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationEvidence {
    pub verified: bool,
    pub provenance: Provenance,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionResult {
    pub action_id: String,
    pub status: ActionStatus,
    pub outcome_revision: u64,
    pub error_code: Option<String>,
    pub message: Option<String>,
    pub verification: VerificationEvidence,
    #[serde(default)]
    pub observed_effects: Vec<String>,
    /// Optional base64-encoded lossless WebP crop returned by `ObserveRegion`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_webp_b64: Option<String>,
    /// Clamped pixel bounds corresponding to `artifact_webp_b64`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_bounds: Option<Rect>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditRecord {
    pub timestamp_ms: u64,
    pub principal_id: String,
    pub action_id: String,
    pub capability: ActionCapability,
    pub target: String,
    pub allowed: bool,
    pub status: ActionStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PreconditionFailure {
    #[error("revision mismatch: expected {expected}, host is at {actual}")]
    RevisionMismatch { expected: u64, actual: u64 },
    #[error("focused window mismatch: expected '{expected}', active is {actual:?}")]
    FocusMismatch {
        expected: String,
        actual: Option<String>,
    },
    #[error("target element '{node_id}' in window '{window_id}' missing or disabled")]
    ElementUnavailable { window_id: String, node_id: String },
}

/// Validated [`check_preconditions`] against the current host snapshot before execution.
///
/// Checking both `expected_revision` and every explicit [`Precondition`] prevents agents
/// from clicking or typing into a window after focus or state changed mid-flight.
pub fn check_preconditions(
    expected_revision: Option<u64>,
    preconditions: &[Precondition],
    snapshot: &EnvironmentSnapshot,
) -> Result<(), PreconditionFailure> {
    if let Some(expected) = expected_revision
        && snapshot.revision.0 != expected
    {
        return Err(PreconditionFailure::RevisionMismatch {
            expected,
            actual: snapshot.revision.0,
        });
    }
    for cond in preconditions {
        match cond {
            Precondition::RevisionExact { revision } => {
                if snapshot.revision.0 != *revision {
                    return Err(PreconditionFailure::RevisionMismatch {
                        expected: *revision,
                        actual: snapshot.revision.0,
                    });
                }
            }
            Precondition::FocusedWindowId { window_id } => {
                if snapshot.focused_window_id.as_deref() != Some(window_id.as_str()) {
                    return Err(PreconditionFailure::FocusMismatch {
                        expected: window_id.clone(),
                        actual: snapshot.focused_window_id.clone(),
                    });
                }
            }
            Precondition::ElementEnabled { window_id, node_id } => {
                let ok = snapshot
                    .nodes
                    .iter()
                    .any(|n| n.window_id == *window_id && n.id == *node_id && n.enabled);
                if !ok {
                    return Err(PreconditionFailure::ElementUnavailable {
                        window_id: window_id.clone(),
                        node_id: node_id.clone(),
                    });
                }
            }
        }
    }
    Ok(())
}
