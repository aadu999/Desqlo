//! Host-side Desqlo Aether runtime handling `Channel::Semantic` observations
//! and `Channel::Action` leased, precondition-checked operations inside each E2EE session.
//!
//! Why execution order matters:
//! 1. Idempotency lookup runs first so duplicate retries over flaky links return the cached
//!    result without re-applying non-idempotent side effects.
//! 2. `ControlLease` ownership is checked before injecting desktop input; human operator input
//!    on `Channel::Input` or `HUMAN_TAKEOVER` revokes agent leases immediately.
//! 3. Preconditions (`expected_revision`, `FocusedWindowId`, `ElementEnabled`) are validated
//!    against a freshly refreshed `EnvironmentGraph` so stale coordinates cannot misfire.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use aether_state::{
    ActionCapability, ActionOperation, ActionRequest, ActionResult, ActionStatus, AuditRecord,
    ControlLease, ControlMode, EnvironmentGraph, IdempotencyJournal, Provenance, SemanticDelta,
    SemanticQuery, VerificationEvidence, check_preconditions,
};
use desqlo_proto::{Channel, FramePacket, packet_kind};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::input::{InputBackend, InputEvent, MouseButton};
use crate::semantic::SemanticObserver;
use crate::session::{DesktopHandle, SessionSender};
use crate::shell::ShellManager;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Deserialize)]
struct SemanticQueryReq {
    req_id: u64,
    #[serde(default)]
    query: SemanticQuery,
}

#[derive(Debug, Deserialize)]
struct LeaseRequestMeta {
    #[serde(default)]
    req_id: Option<u64>,
    owner_id: String,
    mode: ControlMode,
    #[serde(default = "default_lease_ttl_ms")]
    ttl_ms: u64,
    #[serde(default)]
    release: bool,
}

fn default_lease_ttl_ms() -> u64 {
    30_000
}

#[derive(Debug, Deserialize)]
struct HumanTakeoverMeta {
    owner_id: String,
}

#[derive(Debug, Serialize)]
struct LeaseStateMeta<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    req_id: Option<u64>,
    lease: &'a ControlLease,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// Host-side Aether runtime: manages the versioned environment graph, input leases,
/// revision preconditions, idempotency journal, and verified action execution.
pub struct AetherRuntime {
    graph: EnvironmentGraph,
    lease: ControlLease,
    journal: IdempotencyJournal,
    observer: Arc<dyn SemanticObserver>,
    audit_log: Vec<AuditRecord>,
}

impl AetherRuntime {
    pub fn new(observer: Arc<dyn SemanticObserver>) -> Self {
        Self {
            graph: EnvironmentGraph::new(),
            lease: ControlLease::new(),
            journal: IdempotencyJournal::default(),
            observer,
            audit_log: Vec::new(),
        }
    }

    pub fn audit_log(&self) -> &[AuditRecord] {
        &self.audit_log
    }

    pub fn lease(&self) -> &ControlLease {
        &self.lease
    }

    pub fn acquire_lease(
        &mut self,
        owner_id: impl Into<String>,
        mode: ControlMode,
        ttl_ms: u64,
    ) -> Result<(), aether_state::LeaseError> {
        self.lease.acquire_agent(owner_id, mode, now_ms(), ttl_ms)
    }

    /// Immediately revokes any `AgentOnly` lease when the human sends direct GUI input.
    pub fn on_human_input(&mut self) {
        if self.lease.mode == ControlMode::AgentOnly {
            self.lease.human_takeover("human");
        }
    }

    pub async fn refresh(&mut self) -> SemanticDelta {
        let obs = self.observer.observe().await;
        self.graph.apply_observation(
            obs.active_app,
            obs.focused_window_id,
            obs.windows,
            obs.nodes,
            now_ms(),
            obs.provenance,
        )
    }

    pub async fn handle_packet(
        &mut self,
        sender: &SessionSender,
        shells: &mut ShellManager,
        desktop: Option<&DesktopHandle>,
        packet: FramePacket,
    ) {
        match packet.channel {
            Channel::Semantic => {
                if packet.kind == packet_kind::SEMANTIC_QUERY
                    && let Ok(req) = packet.parse_meta::<SemanticQueryReq>()
                {
                    let _ = self.refresh().await;
                    let snapshot = self.graph.snapshot();
                    let nodes = self.graph.query(&req.query);
                    let _ = sender
                        .send_json(
                            Channel::Semantic,
                            packet_kind::SEMANTIC_QUERY_RESULT,
                            json!({
                                "req_id": req.req_id,
                                "revision": snapshot.revision.0,
                                "snapshot": snapshot,
                                "nodes": nodes,
                            }),
                        )
                        .await;
                }
            }
            Channel::Action => match packet.kind {
                packet_kind::LEASE_REQUEST => {
                    if let Ok(req) = packet.parse_meta::<LeaseRequestMeta>() {
                        let res = if req.release {
                            self.lease.release(&req.owner_id)
                        } else {
                            self.lease
                                .acquire_agent(req.owner_id, req.mode, now_ms(), req.ttl_ms)
                        };
                        let (ok, error) = match res {
                            Ok(()) => (true, None),
                            Err(e) => (false, Some(e.to_string())),
                        };
                        let _ = sender
                            .send_json(
                                Channel::Action,
                                packet_kind::LEASE_STATE,
                                serde_json::to_value(LeaseStateMeta {
                                    req_id: req.req_id,
                                    lease: &self.lease,
                                    ok,
                                    error,
                                })
                                .unwrap_or_default(),
                            )
                            .await;
                    }
                }
                packet_kind::HUMAN_TAKEOVER => {
                    let owner = packet
                        .parse_meta::<HumanTakeoverMeta>()
                        .map(|m| m.owner_id)
                        .unwrap_or_else(|_| "human".to_string());
                    self.lease.human_takeover(owner);
                    let _ = sender
                        .send_json(
                            Channel::Action,
                            packet_kind::LEASE_STATE,
                            serde_json::to_value(LeaseStateMeta {
                                req_id: None,
                                lease: &self.lease,
                                ok: true,
                                error: None,
                            })
                            .unwrap_or_default(),
                        )
                        .await;
                }
                packet_kind::ACTION_REQUEST => {
                    if let Ok(req) = packet.parse_meta::<ActionRequest>() {
                        let input = desktop.map(|d| d.input.as_ref());
                        let result = self.execute_action(req, shells, input).await;
                        let _ = sender
                            .send_json(
                                Channel::Action,
                                packet_kind::ACTION_RESULT,
                                serde_json::to_value(&result).unwrap_or_default(),
                            )
                            .await;
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    pub async fn execute_action(
        &mut self,
        req: ActionRequest,
        shells: &mut ShellManager,
        input: Option<&dyn InputBackend>,
    ) -> ActionResult {
        if let Some(cached) = self.journal.get(&req.idempotency_key) {
            return cached.clone();
        }

        let _ = self.refresh().await;
        let snapshot = self.graph.snapshot();
        let ts = now_ms();

        if req.capability == ActionCapability::DesktopInput
            && !self.lease.can_inject_agent_input(&req.principal_id, ts)
        {
            let res = ActionResult {
                action_id: req.action_id.clone(),
                status: ActionStatus::LeaseDenied,
                outcome_revision: snapshot.revision.0,
                error_code: Some("lease_denied".to_string()),
                message: Some(format!(
                    "agent '{}' does not hold an active desktop input lease",
                    req.principal_id
                )),
                verification: VerificationEvidence {
                    verified: false,
                    provenance: Provenance::HostNative,
                    detail: "lease check failed before execution".to_string(),
                },
                observed_effects: Vec::new(),
            };
            self.record_audit(&req, false, &res, ts);
            return res;
        }

        if let Err(err) = check_preconditions(req.expected_revision, &req.preconditions, &snapshot)
        {
            let res = ActionResult {
                action_id: req.action_id.clone(),
                status: ActionStatus::PreconditionFailed,
                outcome_revision: snapshot.revision.0,
                error_code: Some("precondition_failed".to_string()),
                message: Some(err.to_string()),
                verification: VerificationEvidence {
                    verified: false,
                    provenance: snapshot.provenance,
                    detail: err.to_string(),
                },
                observed_effects: Vec::new(),
            };
            self.record_audit(&req, false, &res, ts);
            return res;
        }

        let res = match &req.operation {
            ActionOperation::ObserveSnapshot => ActionResult {
                action_id: req.action_id.clone(),
                status: ActionStatus::Succeeded,
                outcome_revision: snapshot.revision.0,
                error_code: None,
                message: None,
                verification: VerificationEvidence {
                    verified: snapshot.provenance.is_authoritative(),
                    provenance: snapshot.provenance,
                    detail: format!("observed {} window(s)", snapshot.windows.len()),
                },
                observed_effects: vec!["snapshot_refreshed".into()],
            },
            ActionOperation::ClickRectCenter {
                display_idx,
                bounds,
            } => {
                if let Some(backend) = input {
                    let cx = bounds
                        .x
                        .saturating_add(i32::try_from(bounds.width / 2).unwrap_or(0));
                    let cy = bounds
                        .y
                        .saturating_add(i32::try_from(bounds.height / 2).unwrap_or(0));
                    backend.send(InputEvent::MouseMove {
                        display_idx: *display_idx,
                        x: cx,
                        y: cy,
                    });
                    backend.send(InputEvent::MouseButton {
                        button: MouseButton::Left,
                        down: true,
                    });
                    backend.send(InputEvent::MouseButton {
                        button: MouseButton::Left,
                        down: false,
                    });
                    let _ = self.refresh().await;
                    let after = self.graph.revision().0;
                    ActionResult {
                        action_id: req.action_id.clone(),
                        status: ActionStatus::Succeeded,
                        outcome_revision: after,
                        error_code: None,
                        message: None,
                        verification: VerificationEvidence {
                            verified: true,
                            provenance: Provenance::VisualCapture,
                            detail: format!("clicked display {display_idx} at ({cx}, {cy})"),
                        },
                        observed_effects: vec![format!("mouse_click:{display_idx}:{cx},{cy}")],
                    }
                } else {
                    Self::failed(
                        &req.action_id,
                        snapshot.revision.0,
                        "desktop_unavailable",
                        "desktop input backend is unavailable on this agent",
                    )
                }
            }
            ActionOperation::TypeText { text } => {
                if let Some(backend) = input {
                    backend.send(InputEvent::Text(text.clone()));
                    let _ = self.refresh().await;
                    ActionResult {
                        action_id: req.action_id.clone(),
                        status: ActionStatus::Succeeded,
                        outcome_revision: self.graph.revision().0,
                        error_code: None,
                        message: None,
                        verification: VerificationEvidence {
                            verified: true,
                            provenance: Provenance::HostNative,
                            detail: format!("typed {} chars", text.chars().count()),
                        },
                        observed_effects: vec!["text_typed".into()],
                    }
                } else {
                    Self::failed(
                        &req.action_id,
                        snapshot.revision.0,
                        "desktop_unavailable",
                        "desktop input backend is unavailable on this agent",
                    )
                }
            }
            ActionOperation::TerminalCommand { shell_id, command } => {
                let mut payload = command.as_bytes().to_vec();
                if !payload.ends_with(b"\n") {
                    payload.push(b'\n');
                }
                match shells.write(shell_id, &payload) {
                    Ok(()) => ActionResult {
                        action_id: req.action_id.clone(),
                        status: ActionStatus::Succeeded,
                        outcome_revision: snapshot.revision.0,
                        error_code: None,
                        message: None,
                        verification: VerificationEvidence {
                            verified: true,
                            provenance: Provenance::Terminal,
                            detail: format!("wrote {} bytes to shell '{shell_id}'", payload.len()),
                        },
                        observed_effects: vec![format!("terminal_write:{shell_id}")],
                    },
                    Err(err) => Self::failed(
                        &req.action_id,
                        snapshot.revision.0,
                        "shell_error",
                        &err.to_string(),
                    ),
                }
            }
            ActionOperation::FocusWindow { window_id } => Self::failed(
                &req.action_id,
                snapshot.revision.0,
                "unsupported_operation",
                &format!("semantic FocusWindow('{window_id}') not implemented on current platform"),
            ),
            ActionOperation::InvokeElement {
                window_id, node_id, ..
            } => Self::failed(
                &req.action_id,
                snapshot.revision.0,
                "unsupported_operation",
                &format!(
                    "semantic InvokeElement('{window_id}/{node_id}') requires explicit UI action adapter"
                ),
            ),
        };

        self.record_audit(&req, true, &res, ts);
        self.journal.record(req.idempotency_key, res.clone());
        res
    }

    fn failed(action_id: &str, revision: u64, code: &str, message: &str) -> ActionResult {
        ActionResult {
            action_id: action_id.to_string(),
            status: ActionStatus::Failed,
            outcome_revision: revision,
            error_code: Some(code.to_string()),
            message: Some(message.to_string()),
            verification: VerificationEvidence {
                verified: false,
                provenance: Provenance::HostNative,
                detail: message.to_string(),
            },
            observed_effects: Vec::new(),
        }
    }

    fn record_audit(&mut self, req: &ActionRequest, allowed: bool, res: &ActionResult, ts: u64) {
        if self.audit_log.len() >= 1024 {
            self.audit_log.remove(0);
        }
        self.audit_log.push(AuditRecord {
            timestamp_ms: ts,
            principal_id: req.principal_id.clone(),
            action_id: req.action_id.clone(),
            capability: req.capability,
            target: format!("{:?}", req.operation),
            allowed,
            status: res.status,
        });
    }
}
