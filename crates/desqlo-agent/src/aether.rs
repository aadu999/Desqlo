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
    ActionCapability, ActionOperation, ActionRequest, ActionResult, ActionStatus, ApprovalRequest,
    AuditRecord, ControlLease, ControlMode, EnvironmentGraph, ExecutionPolicy, IdempotencyJournal,
    PolicyVerdict, Provenance, Rect, SemanticDelta, SemanticQuery, TaskBudget, TaskState,
    TaskStore, VerificationEvidence, check_preconditions,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use desqlo_proto::{Channel, FramePacket, packet_kind};
use image::ExtendedColorType;
use image::codecs::webp::WebPEncoder;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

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
    #[serde(default)]
    include_processes: bool,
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

#[derive(Debug, Deserialize)]
struct SemanticSubscribeMeta {
    #[serde(default)]
    subscribe: bool,
}

#[derive(Debug, Deserialize)]
struct TaskUpdateMeta {
    task_id: String,
    #[serde(default)]
    principal_id: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    budget: Option<TaskBudget>,
    #[serde(default)]
    require_approval: bool,
    #[serde(default)]
    new_state: Option<TaskState>,
    #[serde(default)]
    query: bool,
}

#[derive(Debug, Deserialize)]
struct ApprovalRequestMeta {
    approval_id: String,
    task_id: String,
    action_id: String,
    principal_id: String,
    summary: String,
}

#[derive(Debug, Deserialize)]
struct ApprovalDecisionMeta {
    approval_id: String,
    approved: bool,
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
/// revision preconditions, idempotency journal, task store, execution policy, and
/// verified action execution.
pub struct AetherRuntime {
    graph: EnvironmentGraph,
    lease: ControlLease,
    journal: IdempotencyJournal,
    observer: Arc<dyn SemanticObserver>,
    audit_log: Vec<AuditRecord>,
    task_store: TaskStore,
    policy: ExecutionPolicy,
    semantic_subscribed: bool,
}

impl AetherRuntime {
    pub fn new(observer: Arc<dyn SemanticObserver>) -> Self {
        Self {
            graph: EnvironmentGraph::new(),
            lease: ControlLease::new(),
            journal: IdempotencyJournal::default(),
            observer,
            audit_log: Vec::new(),
            task_store: TaskStore::default(),
            policy: ExecutionPolicy::default(),
            semantic_subscribed: false,
        }
    }

    pub fn audit_log(&self) -> &[AuditRecord] {
        &self.audit_log
    }

    pub fn lease(&self) -> &ControlLease {
        &self.lease
    }

    pub fn policy(&self) -> &ExecutionPolicy {
        &self.policy
    }

    pub fn set_policy(&mut self, policy: ExecutionPolicy) {
        self.policy = policy;
    }

    pub fn task_store(&self) -> &TaskStore {
        &self.task_store
    }

    pub fn task_store_mut(&mut self) -> &mut TaskStore {
        &mut self.task_store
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

    /// Refresh the environment graph and, if a viewer has subscribed via
    /// `SEMANTIC_SUBSCRIBE`, emit `SEMANTIC_DELTA` and/or `SEMANTIC_EVENT`
    /// when active_app, focused_window, or window list changed.
    pub async fn refresh_and_notify(&mut self, sender: &SessionSender) -> SemanticDelta {
        let delta = self.refresh().await;
        if self.semantic_subscribed {
            self.emit_delta(sender, &delta).await;
        }
        delta
    }

    async fn emit_delta(&self, sender: &SessionSender, delta: &SemanticDelta) {
        let changed = delta.from_revision != delta.to_revision;
        if changed {
            let _ = sender
                .send_json(
                    Channel::Semantic,
                    packet_kind::SEMANTIC_DELTA,
                    serde_json::to_value(delta).unwrap_or_default(),
                )
                .await;
        }
        let has_event = delta.focused_window_changed.is_some()
            || !delta.windows_upsert.is_empty()
            || !delta.windows_removed.is_empty();
        if has_event {
            let _ = sender
                .send_json(
                    Channel::Semantic,
                    packet_kind::SEMANTIC_EVENT,
                    json!({
                        "revision": delta.to_revision.0,
                        "active_app": delta.active_app,
                        "focused_window_changed": delta.focused_window_changed,
                        "windows_added": delta.windows_upsert.len(),
                        "windows_removed": delta.windows_removed.len(),
                    }),
                )
                .await;
        }
    }

    pub async fn handle_packet(
        &mut self,
        sender: &SessionSender,
        shells: &mut ShellManager,
        desktop: Option<&DesktopHandle>,
        packet: FramePacket,
    ) {
        match packet.channel {
            Channel::Semantic => match packet.kind {
                packet_kind::SEMANTIC_QUERY => {
                    if let Ok(req) = packet.parse_meta::<SemanticQueryReq>() {
                        let _ = self.refresh().await;
                        let snapshot = self.graph.snapshot();
                        let nodes = self.graph.query(&req.query);
                        let processes = if req.include_processes {
                            self.observer.processes().await
                        } else {
                            None
                        };
                        self.task_store.expire_due(now_ms());
                        let audit_tail: Vec<AuditRecord> =
                            self.audit_log.iter().rev().take(25).cloned().collect();
                        let _ = sender
                            .send_json(
                                Channel::Semantic,
                                packet_kind::SEMANTIC_QUERY_RESULT,
                                json!({
                                    "req_id": req.req_id,
                                    "revision": snapshot.revision.0,
                                    "snapshot": snapshot,
                                    "nodes": nodes,
                                    "processes": processes,
                                    "lease": &self.lease,
                                    "audit_log": audit_tail,
                                    "tasks": self.task_store.list_tasks(),
                                    "approvals": self.task_store.list_pending_approvals(),
                                }),
                            )
                            .await;
                    }
                }
                packet_kind::SEMANTIC_SUBSCRIBE => {
                    if let Ok(meta) = packet.parse_meta::<SemanticSubscribeMeta>() {
                        self.semantic_subscribed = meta.subscribe;
                    }
                }
                _ => {}
            },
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
                        let result = self
                            .execute_action_with_desktop(req, shells, input, desktop)
                            .await;
                        let _ = sender
                            .send_json(
                                Channel::Action,
                                packet_kind::ACTION_RESULT,
                                serde_json::to_value(&result).unwrap_or_default(),
                            )
                            .await;
                    }
                }
                packet_kind::TASK_UPDATE => {
                    if let Ok(meta) = packet.parse_meta::<TaskUpdateMeta>() {
                        let ts = now_ms();
                        self.task_store.expire_due(ts);
                        let (ok, error, task_json) = if meta.task_id.trim().is_empty()
                            || meta.task_id.len() > 256
                            || meta.principal_id.len() > 256
                            || meta.description.len() > 4096
                        {
                            (false, Some("invalid task metadata".into()), json!(null))
                        } else if meta.query {
                            match self.task_store.get_task(&meta.task_id) {
                                Some(task) => {
                                    (true, None, serde_json::to_value(task).unwrap_or_default())
                                }
                                None => (
                                    false,
                                    Some(format!("task '{}' not found", meta.task_id)),
                                    json!(null),
                                ),
                            }
                        } else if meta.new_state == Some(TaskState::WaitingApproval)
                            || (meta.new_state == Some(TaskState::Running)
                                && self
                                    .task_store
                                    .get_task(&meta.task_id)
                                    .is_some_and(|t| t.state == TaskState::WaitingApproval))
                        {
                            (false, Some("use the approval workflow".into()), json!(null))
                        } else if let Some(new_state) = meta.new_state {
                            match self.task_store.transition(&meta.task_id, new_state, ts) {
                                Ok(task) => {
                                    (true, None, serde_json::to_value(task).unwrap_or_default())
                                }
                                Err(e) => (false, Some(e.to_string()), json!(null)),
                            }
                        } else {
                            let mut budget = meta.budget.unwrap_or_default();
                            budget.actions_used = 0;
                            budget.observations_used = 0;
                            budget.started_at_ms = None;
                            let task = self.task_store.create_task(
                                meta.task_id,
                                meta.principal_id,
                                meta.description,
                                budget,
                                ts,
                                meta.require_approval,
                            );
                            (true, None, serde_json::to_value(task).unwrap_or_default())
                        };
                        let _ = sender
                            .send_json(
                                Channel::Action,
                                packet_kind::TASK_UPDATE,
                                json!({ "ok": ok, "error": error, "task": task_json }),
                            )
                            .await;
                    }
                }
                packet_kind::APPROVAL_REQUEST => {
                    if let Ok(meta) = packet.parse_meta::<ApprovalRequestMeta>() {
                        let ts = now_ms();
                        match self.task_store.request_approval(
                            meta.approval_id,
                            meta.task_id,
                            meta.action_id,
                            meta.principal_id,
                            meta.summary,
                            ts,
                        ) {
                            Ok(approval) => {
                                let _ = sender
                                    .send_json(
                                        Channel::Action,
                                        packet_kind::APPROVAL_REQUEST,
                                        serde_json::to_value(approval).unwrap_or_default(),
                                    )
                                    .await;
                            }
                            Err(e) => {
                                let _ = sender
                                    .send_json(
                                        Channel::Action,
                                        packet_kind::APPROVAL_REQUEST,
                                        json!({ "ok": false, "error": e.to_string() }),
                                    )
                                    .await;
                            }
                        }
                    }
                }
                packet_kind::APPROVAL_DECISION => {
                    if let Ok(meta) = packet.parse_meta::<ApprovalDecisionMeta>() {
                        let ts = now_ms();
                        match self
                            .task_store
                            .decide_approval(&meta.approval_id, meta.approved, ts)
                        {
                            Ok((approval, task)) => {
                                let _ = sender
                                    .send_json(
                                        Channel::Action,
                                        packet_kind::APPROVAL_DECISION,
                                        json!({
                                            "ok": true,
                                            "approval": approval,
                                            "task": task,
                                        }),
                                    )
                                    .await;
                            }
                            Err(e) => {
                                let _ = sender
                                    .send_json(
                                        Channel::Action,
                                        packet_kind::APPROVAL_DECISION,
                                        json!({
                                            "ok": false,
                                            "error": e.to_string(),
                                            "approval_id": meta.approval_id,
                                        }),
                                    )
                                    .await;
                            }
                        }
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
        self.execute_action_with_desktop(req, shells, input, None)
            .await
    }

    pub async fn execute_action_with_desktop(
        &mut self,
        req: ActionRequest,
        shells: &mut ShellManager,
        input: Option<&dyn InputBackend>,
        desktop: Option<&DesktopHandle>,
    ) -> ActionResult {
        let revision = self.graph.revision().0;
        if req.action_id.trim().is_empty()
            || req.action_id.len() > 256
            || req.principal_id.trim().is_empty()
            || req.principal_id.len() > 256
            || req
                .task_id
                .as_ref()
                .is_some_and(|id| id.trim().is_empty() || id.len() > 256)
        {
            return Self::failed(
                &req.action_id,
                revision,
                "invalid_action_identity",
                "identifiers must be 1 to 256 bytes",
            );
        }
        if req.idempotency_key.trim().is_empty() || req.idempotency_key.len() > 256 {
            return Self::failed(
                &req.action_id,
                revision,
                "invalid_idempotency_key",
                "provide a nonempty key of at most 256 bytes",
            );
        }
        // Action IDs correlate individual transport attempts. The operation, authority,
        // target and preconditions must remain identical across attempts.
        let binding: [u8; 32] = Sha256::digest(
            serde_json::to_vec(&(
                &req.principal_id,
                &req.session_id,
                &req.task_id,
                req.expected_revision,
                &req.preconditions,
                req.capability,
                &req.operation,
                req.timeout_ms,
            ))
            .expect("typed action fields are JSON serializable"),
        )
        .into();
        match self.journal.get(&req.idempotency_key, binding) {
            Ok(None) => {}
            Ok(Some(cached)) if self.policy.evaluate(&req) == PolicyVerdict::Allow => {
                let mut result = cached.clone();
                result.action_id.clone_from(&req.action_id);
                return result;
            }
            other => {
                use aether_state::journal::RetryError;
                let (code, reason) = match other {
                    Err(RetryError::Conflict) => (
                        "idempotency_conflict",
                        "retry differs from the recorded action",
                    ),
                    Err(RetryError::ResultExpired) => (
                        "result_expired",
                        "cached result expired, action was not repeated",
                    ),
                    Ok(_) => ("policy_denied", "current policy disallows this retry"),
                };
                let mut res = Self::failed(&req.action_id, revision, code, reason);
                res.status = ActionStatus::Rejected;
                self.record_audit(&req, false, &res, now_ms());
                return res;
            }
        }

        let _ = self.refresh().await;
        let snapshot = self.graph.snapshot();
        let ts = now_ms();

        self.task_store.expire_due(ts);
        if let Some(id) = &req.task_id
            && !self.task_store.get_task(id).is_some_and(|t| {
                t.state == TaskState::Running && t.principal_id == req.principal_id
            })
        {
            let res = Self::failed(
                &req.action_id,
                snapshot.revision.0,
                "task_inactive",
                "a running task owned by this principal is required",
            );
            self.record_audit(&req, false, &res, ts);
            return res;
        }
        // ── Policy evaluation ────────────────────────────────────────
        match self.policy.evaluate(&req) {
            PolicyVerdict::Allow => {}
            PolicyVerdict::Deny { reason } => {
                let res = ActionResult {
                    action_id: req.action_id.clone(),
                    status: ActionStatus::Rejected,
                    outcome_revision: snapshot.revision.0,
                    error_code: Some("policy_denied".to_string()),
                    message: Some(reason.clone()),
                    verification: VerificationEvidence {
                        verified: false,
                        provenance: Provenance::HostNative,
                        detail: reason,
                    },
                    observed_effects: Vec::new(),
                    artifact_webp_b64: None,
                    artifact_bounds: None,
                };
                self.record_audit(&req, false, &res, ts);
                return res;
            }
            PolicyVerdict::RequireApproval { reason } => {
                if let Some(ref task_id) = req.task_id {
                    let approval_id = format!("policy-{}", req.action_id);
                    if let Ok(approval) = self.task_store.request_approval(
                        approval_id,
                        task_id.clone(),
                        req.action_id.clone(),
                        req.principal_id.clone(),
                        reason.clone(),
                        ts,
                    ) {
                        let res = Self::approval_gate_result(
                            &req.action_id,
                            snapshot.revision.0,
                            approval,
                        );
                        self.record_audit(&req, false, &res, ts);
                        return res;
                    }
                }
                // No task context to gate on — deny outright
                let res = ActionResult {
                    action_id: req.action_id.clone(),
                    status: ActionStatus::Rejected,
                    outcome_revision: snapshot.revision.0,
                    error_code: Some("policy_denied".to_string()),
                    message: Some(format!("{reason} (no task context for approval gate)")),
                    verification: VerificationEvidence {
                        verified: false,
                        provenance: Provenance::HostNative,
                        detail: reason,
                    },
                    observed_effects: Vec::new(),
                    artifact_webp_b64: None,
                    artifact_bounds: None,
                };
                self.record_audit(&req, false, &res, ts);
                return res;
            }
        }

        if let Some(ref task_id) = req.task_id {
            let is_observation = matches!(
                req.operation,
                ActionOperation::ObserveRegion { .. } | ActionOperation::ObserveSnapshot
            );
            if let Err(err) = self
                .task_store
                .check_and_consume_budget(task_id, is_observation, ts)
            {
                let res = ActionResult {
                    action_id: req.action_id.clone(),
                    status: ActionStatus::Rejected,
                    outcome_revision: snapshot.revision.0,
                    error_code: Some("budget_exceeded".to_string()),
                    message: Some(err.to_string()),
                    verification: VerificationEvidence {
                        verified: false,
                        provenance: Provenance::HostNative,
                        detail: err.to_string(),
                    },
                    observed_effects: Vec::new(),
                    artifact_webp_b64: None,
                    artifact_bounds: None,
                };
                self.record_audit(&req, false, &res, ts);
                return res;
            }
            if self
                .task_store
                .get_task(task_id)
                .is_some_and(|t| t.require_approval)
            {
                let approval_id = format!("auto-{}", req.action_id);
                if let Ok(approval) = self.task_store.request_approval(
                    approval_id,
                    task_id.clone(),
                    req.action_id.clone(),
                    req.principal_id.clone(),
                    operation_label(&req.operation).into(),
                    ts,
                ) {
                    let res =
                        Self::approval_gate_result(&req.action_id, snapshot.revision.0, approval);
                    self.record_audit(&req, false, &res, ts);
                    return res;
                }
                let res = Self::failed(
                    &req.action_id,
                    snapshot.revision.0,
                    "approval_failed",
                    "could not create approval",
                );
                self.record_audit(&req, false, &res, ts);
                return res;
            }
        }

        let interactive = matches!(
            req.capability,
            ActionCapability::DesktopInput | ActionCapability::SemanticAction
        );
        if interactive && !self.lease.can_inject_agent_input(&req.principal_id, ts) {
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
                artifact_webp_b64: None,
                artifact_bounds: None,
            };
            self.record_audit(&req, false, &res, ts);
            return res;
        }

        if interactive && req.expected_revision.is_none() {
            let mut res = Self::failed(
                &req.action_id,
                snapshot.revision.0,
                "revision_required",
                "supply the observed desktop revision",
            );
            res.status = ActionStatus::PreconditionFailed;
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
                artifact_webp_b64: None,
                artifact_bounds: None,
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
                artifact_webp_b64: None,
                artifact_bounds: None,
            },
            ActionOperation::ObserveRegion {
                display_idx,
                bounds,
            } => Self::capture_region_webp(
                &req.action_id,
                snapshot.revision.0,
                desktop,
                *display_idx,
                *bounds,
            ),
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
                        artifact_webp_b64: None,
                        artifact_bounds: None,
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
                        artifact_webp_b64: None,
                        artifact_bounds: None,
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
                        artifact_webp_b64: None,
                        artifact_bounds: None,
                    },
                    Err(err) => Self::failed(
                        &req.action_id,
                        snapshot.revision.0,
                        "shell_error",
                        &err.to_string(),
                    ),
                }
            }
            ActionOperation::FocusWindow { window_id } => {
                let win = snapshot.windows.iter().find(|w| w.id == *window_id);
                match win {
                    Some(w) => {
                        if let Some(backend) = input {
                            let cx = w.bounds.x + (w.bounds.width as i32 / 2);
                            let cy = w.bounds.y + (w.bounds.height as i32 / 2);
                            backend.send(InputEvent::MouseMove {
                                display_idx: w.display_idx.unwrap_or(0),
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
                            ActionResult {
                                action_id: req.action_id.clone(),
                                status: ActionStatus::Succeeded,
                                outcome_revision: self.graph.revision().0,
                                error_code: None,
                                message: None,
                                verification: VerificationEvidence {
                                    verified: true,
                                    provenance: Provenance::Accessibility,
                                    detail: format!(
                                        "focused window '{window_id}' via click at ({cx}, {cy})"
                                    ),
                                },
                                observed_effects: vec![format!("focus_window:{window_id}")],
                                artifact_webp_b64: None,
                                artifact_bounds: None,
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
                    None => Self::failed(
                        &req.action_id,
                        snapshot.revision.0,
                        "window_not_found",
                        &format!("window '{window_id}' not found in current snapshot"),
                    ),
                }
            }
            ActionOperation::InvokeElement {
                window_id,
                node_id,
                action: _,
            } => {
                let node = snapshot
                    .nodes
                    .iter()
                    .find(|n| n.window_id == *window_id && n.id == *node_id);
                Self::invoke_node_click(
                    &req.action_id,
                    &snapshot,
                    node,
                    node_id,
                    input,
                    &mut self.graph,
                    self.observer.as_ref(),
                )
                .await
            }
            ActionOperation::InvokeSemanticElement { node_id, action: _ } => {
                let node = snapshot.nodes.iter().find(|n| n.id == *node_id);
                Self::invoke_node_click(
                    &req.action_id,
                    &snapshot,
                    node,
                    node_id,
                    input,
                    &mut self.graph,
                    self.observer.as_ref(),
                )
                .await
            }
        };

        self.record_audit(&req, true, &res, ts);
        self.journal
            .record(req.idempotency_key, binding, res.clone());
        res
    }

    fn capture_region_webp(
        action_id: &str,
        revision: u64,
        desktop: Option<&DesktopHandle>,
        display_idx: u32,
        bounds: Rect,
    ) -> ActionResult {
        let Some(handle) = desktop else {
            return Self::failed(
                action_id,
                revision,
                "desktop_unavailable",
                "desktop capture backend is unavailable on this agent",
            );
        };
        let frame = {
            let Ok(mut cap) = handle.capture.lock() else {
                return Self::failed(
                    action_id,
                    revision,
                    "capture_lock_failed",
                    "capture mutex poisoned",
                );
            };
            match cap.capture(display_idx) {
                Ok(f) => f,
                Err(err) => {
                    return Self::failed(action_id, revision, "capture_failed", &err.to_string());
                }
            }
        };
        if frame.width == 0 || frame.height == 0 {
            return Self::failed(
                action_id,
                revision,
                "empty_frame",
                "captured display frame has zero dimensions",
            );
        }
        let x0 = (bounds.x.max(0) as u32).min(frame.width.saturating_sub(1));
        let y0 = (bounds.y.max(0) as u32).min(frame.height.saturating_sub(1));
        let max_w = frame.width - x0;
        let max_h = frame.height - y0;
        let w = bounds.width.clamp(1, max_w.min(1920));
        let h = bounds.height.clamp(1, max_h.min(1080));
        let clamped = Rect {
            x: x0 as i32,
            y: y0 as i32,
            width: w,
            height: h,
        };
        let mut crop = Vec::with_capacity((w as usize) * (h as usize) * 4);
        let stride = frame.width as usize * 4;
        let row_bytes = w as usize * 4;
        for row in y0..(y0 + h) {
            let start = row as usize * stride + x0 as usize * 4;
            let end = start + row_bytes;
            if end > frame.rgba.len() {
                return Self::failed(
                    action_id,
                    revision,
                    "capture_bounds_invalid",
                    "captured RGBA buffer smaller than expected dimensions",
                );
            }
            crop.extend_from_slice(&frame.rgba[start..end]);
        }
        let mut webp = Vec::new();
        if let Err(err) =
            WebPEncoder::new_lossless(&mut webp).encode(&crop, w, h, ExtendedColorType::Rgba8)
        {
            return Self::failed(
                action_id,
                revision,
                "encode_failed",
                &format!("WebP encode error: {err}"),
            );
        }
        ActionResult {
            action_id: action_id.to_string(),
            status: ActionStatus::Succeeded,
            outcome_revision: revision,
            error_code: None,
            message: None,
            verification: VerificationEvidence {
                verified: true,
                provenance: Provenance::VisualCapture,
                detail: format!("captured region {w}x{h} at ({x0},{y0}) on display {display_idx}"),
            },
            observed_effects: vec![format!("region_captured:{display_idx}:{x0},{y0}:{w}x{h}")],
            artifact_webp_b64: Some(B64.encode(webp)),
            artifact_bounds: Some(clamped),
        }
    }

    fn approval_gate_result(
        action_id: &str,
        revision: u64,
        approval: &ApprovalRequest,
    ) -> ActionResult {
        ActionResult {
            action_id: action_id.to_string(),
            status: ActionStatus::Rejected,
            outcome_revision: revision,
            error_code: Some("waiting_approval".to_string()),
            message: Some(format!(
                "action requires approval (approval_id='{}')",
                approval.approval_id
            )),
            verification: VerificationEvidence {
                verified: false,
                provenance: Provenance::HostNative,
                detail: "action held for human approval".to_string(),
            },
            observed_effects: Vec::new(),
            artifact_webp_b64: None,
            artifact_bounds: None,
        }
    }

    async fn invoke_node_click(
        action_id: &str,
        snapshot: &aether_state::EnvironmentSnapshot,
        node: Option<&aether_state::SemanticNode>,
        node_id: &str,
        input: Option<&dyn InputBackend>,
        graph: &mut EnvironmentGraph,
        observer: &dyn SemanticObserver,
    ) -> ActionResult {
        let Some(n) = node else {
            return Self::failed(
                action_id,
                snapshot.revision.0,
                "node_not_found",
                &format!("semantic node '{node_id}' not found in current snapshot"),
            );
        };
        if !n.enabled {
            return Self::failed(
                action_id,
                snapshot.revision.0,
                "node_disabled",
                &format!("semantic node '{node_id}' is disabled"),
            );
        }
        let Some(bounds) = n.bounds else {
            return Self::failed(
                action_id,
                snapshot.revision.0,
                "node_no_bounds",
                &format!("semantic node '{node_id}' has no screen bounds"),
            );
        };
        let Some(backend) = input else {
            return Self::failed(
                action_id,
                snapshot.revision.0,
                "desktop_unavailable",
                "desktop input backend is unavailable on this agent",
            );
        };
        let cx = bounds.x + (bounds.width as i32 / 2);
        let cy = bounds.y + (bounds.height as i32 / 2);
        backend.send(InputEvent::MouseMove {
            display_idx: 0,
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
        let obs = observer.observe().await;
        graph.apply_observation(
            obs.active_app,
            obs.focused_window_id,
            obs.windows,
            obs.nodes,
            now_ms(),
            obs.provenance,
        );
        ActionResult {
            action_id: action_id.to_string(),
            status: ActionStatus::Succeeded,
            outcome_revision: graph.revision().0,
            error_code: None,
            message: None,
            verification: VerificationEvidence {
                verified: true,
                provenance: Provenance::Accessibility,
                detail: format!("invoked semantic node '{node_id}' via click at ({cx}, {cy})"),
            },
            observed_effects: vec![format!("invoke_element:{node_id}")],
            artifact_webp_b64: None,
            artifact_bounds: None,
        }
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
            artifact_webp_b64: None,
            artifact_bounds: None,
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
            target: operation_label(&req.operation).into(),
            allowed,
            status: res.status,
        });
    }
}

// Keep keystrokes, terminal arguments and untrusted node data out of audit snapshots.
fn operation_label(operation: &ActionOperation) -> &'static str {
    match operation {
        ActionOperation::ObserveSnapshot => "ObserveSnapshot",
        ActionOperation::ObserveRegion { .. } => "ObserveRegion",
        ActionOperation::FocusWindow { .. } => "FocusWindow",
        ActionOperation::InvokeElement { .. } => "InvokeElement",
        ActionOperation::InvokeSemanticElement { .. } => "InvokeSemanticElement",
        ActionOperation::ClickRectCenter { .. } => "ClickRectCenter",
        ActionOperation::TypeText { .. } => "TypeText",
        ActionOperation::TerminalCommand { .. } => "TerminalCommand",
    }
}
