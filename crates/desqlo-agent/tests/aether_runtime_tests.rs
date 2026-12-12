use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use aether_state::{
    ActionCapability, ActionOperation, ActionRequest, ActionStatus, ControlMode, ExecutionPolicy,
    Precondition, Provenance, Rect, SemanticNode, TaskBudget, TaskState, WindowInfo,
};
use desqlo_agent::session::DesktopHandle;
use desqlo_agent::{
    AetherRuntime, CaptureBackend, InputBackend, InputEvent, ObservedEnvironment, RawFrame,
    SemanticObserver, ShellManager,
};
use desqlo_proto::DisplayInfo;
use tokio::sync::mpsc;

#[derive(Default)]
struct RecordingInput {
    events: Mutex<Vec<InputEvent>>,
}

impl InputBackend for RecordingInput {
    fn send(&self, event: InputEvent) {
        self.events.lock().unwrap().push(event);
    }
}

struct MockObserver {
    state: Mutex<ObservedEnvironment>,
}

impl MockObserver {
    fn new(env: ObservedEnvironment) -> Self {
        Self {
            state: Mutex::new(env),
        }
    }

    fn set(&self, env: ObservedEnvironment) {
        *self.state.lock().unwrap() = env;
    }
}

impl SemanticObserver for MockObserver {
    fn observe(&self) -> Pin<Box<dyn Future<Output = ObservedEnvironment> + Send + '_>> {
        let obs = self.state.lock().unwrap().clone();
        Box::pin(async move { obs })
    }
}

fn ts_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn env_with_window(win_id: &str, app: &str, btn_enabled: bool) -> ObservedEnvironment {
    ObservedEnvironment {
        active_app: Some(app.into()),
        focused_window_id: Some(win_id.into()),
        windows: vec![WindowInfo {
            id: win_id.into(),
            app_id: app.into(),
            title: app.into(),
            bounds: Rect {
                x: 0,
                y: 0,
                width: 1280,
                height: 720,
            },
            focused: true,
            pid: Some(100),
            display_idx: Some(0),
        }],
        nodes: vec![SemanticNode {
            id: "btn-submit".into(),
            window_id: win_id.into(),
            role: "push_button".into(),
            name: "Submit".into(),
            value: None,
            bounds: Some(Rect {
                x: 100,
                y: 100,
                width: 80,
                height: 40,
            }),
            focused: false,
            enabled: btn_enabled,
            actions: vec!["click".into()],
            parent_id: None,
        }],
        provenance: Provenance::Accessibility,
    }
}

#[tokio::test]
async fn test_aether_runtime_preconditions_idempotency_and_human_takeover() {
    let observer = Arc::new(MockObserver::new(env_with_window("win-1", "Editor", true)));
    let mut rt = AetherRuntime::new(observer.clone());
    let (shell_tx, _shell_rx) = mpsc::channel(64);
    let mut shells = ShellManager::new(shell_tx);
    let input = RecordingInput::default();

    // 1. Initial observation bumps revision from 1 -> 2.
    let delta = rt.refresh().await;
    assert_eq!(delta.to_revision.0, 2);

    // 2. Without an AgentOnly lease, DesktopInput action is rejected cleanly.
    let denied = rt
        .execute_action(
            ActionRequest {
                action_id: "act-1".into(),
                principal_id: "agent-a".into(),
                session_id: "sess-1".into(),
                task_id: None,
                expected_revision: Some(2),
                preconditions: vec![],
                capability: ActionCapability::DesktopInput,
                operation: ActionOperation::ClickRectCenter {
                    display_idx: 0,
                    bounds: Rect {
                        x: 100,
                        y: 100,
                        width: 80,
                        height: 40,
                    },
                },
                idempotency_key: "idem-1".into(),
                timeout_ms: 1000,
            },
            &mut shells,
            Some(&input),
        )
        .await;
    assert_eq!(denied.status, ActionStatus::LeaseDenied);
    assert!(input.events.lock().unwrap().is_empty());

    // 3. Expected revision mismatch returns PreconditionFailed and injects zero input.
    let obs_stale = rt
        .execute_action(
            ActionRequest {
                action_id: "act-stale".into(),
                principal_id: "agent-a".into(),
                session_id: "sess-1".into(),
                task_id: None,
                expected_revision: Some(99),
                preconditions: vec![],
                capability: ActionCapability::SemanticObserve,
                operation: ActionOperation::ObserveSnapshot,
                idempotency_key: "idem-stale".into(),
                timeout_ms: 1000,
            },
            &mut shells,
            Some(&input),
        )
        .await;
    assert_eq!(obs_stale.status, ActionStatus::PreconditionFailed);

    // Execute TerminalCommand against a real PTY shell and verify idempotency deduplication
    shells.open("sh-1", 80, 24).unwrap();
    let cmd_req = ActionRequest {
        action_id: "act-sh".into(),
        principal_id: "agent-a".into(),
        session_id: "sess-1".into(),
        task_id: None,
        expected_revision: Some(2),
        preconditions: vec![Precondition::FocusedWindowId {
            window_id: "win-1".into(),
        }],
        capability: ActionCapability::TerminalExecute,
        operation: ActionOperation::TerminalCommand {
            shell_id: "sh-1".into(),
            command: "echo AETHER_OK".into(),
        },
        idempotency_key: "idem-sh-1".into(),
        timeout_ms: 1000,
    };
    let res1 = rt
        .execute_action(cmd_req.clone(), &mut shells, Some(&input))
        .await;
    assert_eq!(res1.status, ActionStatus::Succeeded);
    assert!(res1.verification.verified);

    // Even if window focus changes now, replaying the same idempotency key returns the cached Succeeded result
    observer.set(env_with_window("win-2", "Browser", false));
    let mut retried = cmd_req.clone();
    retried.action_id = "new-attempt".into();
    let cached = rt
        .execute_action(retried.clone(), &mut shells, Some(&input))
        .await;
    assert_eq!(cached.status, ActionStatus::Succeeded);
    assert_eq!(cached.action_id, "new-attempt");
    retried.operation = ActionOperation::ObserveSnapshot;
    let changed = rt.execute_action(retried, &mut shells, Some(&input)).await;
    assert_eq!(changed.error_code.as_deref(), Some("idempotency_conflict"));
    let mut different = cmd_req.clone();
    different.principal_id = "another".into();
    let changed = rt
        .execute_action(different, &mut shells, Some(&input))
        .await;
    assert_eq!(changed.status, ActionStatus::Rejected);
    let res2 = rt.execute_action(cmd_req, &mut shells, Some(&input)).await;
    assert_eq!(res2.status, ActionStatus::Succeeded);
    assert_eq!(res2.action_id, "act-sh");

    // Clean up shell
    shells.close("sh-1");

    // Acquire AgentOnly lease -> ClickRectCenter executes -> on_human_input() revokes -> subsequent click is LeaseDenied!
    rt.acquire_lease("agent-a", ControlMode::AgentOnly, 10_000)
        .unwrap();
    let click_ok = rt
        .execute_action(
            ActionRequest {
                action_id: "act-click-1".into(),
                principal_id: "agent-a".into(),
                session_id: "sess-1".into(),
                task_id: None,
                expected_revision: Some(3),
                preconditions: vec![],
                capability: ActionCapability::DesktopInput,
                operation: ActionOperation::ClickRectCenter {
                    display_idx: 0,
                    bounds: Rect {
                        x: 100,
                        y: 100,
                        width: 80,
                        height: 40,
                    },
                },
                idempotency_key: "idem-click-1".into(),
                timeout_ms: 1000,
            },
            &mut shells,
            Some(&input),
        )
        .await;
    assert_eq!(click_ok.status, ActionStatus::Succeeded);
    assert_eq!(input.events.lock().unwrap().len(), 3); // move + button down + button up

    rt.on_human_input();
    assert_eq!(rt.lease().mode, ControlMode::HumanOnly);
    let click_denied = rt
        .execute_action(
            ActionRequest {
                action_id: "act-click-2".into(),
                principal_id: "agent-a".into(),
                session_id: "sess-1".into(),
                task_id: None,
                expected_revision: None,
                preconditions: vec![],
                capability: ActionCapability::DesktopInput,
                operation: ActionOperation::ClickRectCenter {
                    display_idx: 0,
                    bounds: Rect {
                        x: 100,
                        y: 100,
                        width: 80,
                        height: 40,
                    },
                },
                idempotency_key: "idem-click-2".into(),
                timeout_ms: 1000,
            },
            &mut shells,
            Some(&input),
        )
        .await;
    assert_eq!(click_denied.status, ActionStatus::LeaseDenied);
}

struct MockCapture;

impl CaptureBackend for MockCapture {
    fn displays(&self) -> Vec<DisplayInfo> {
        vec![DisplayInfo {
            index: 0,
            name: "mock".into(),
            width: 32,
            height: 32,
            is_primary: true,
        }]
    }

    fn capture(&mut self, display_idx: u32) -> anyhow::Result<RawFrame> {
        assert_eq!(display_idx, 0);
        let rgba = [34u8, 139, 230, 255].repeat(32 * 32);
        Ok(RawFrame {
            width: 32,
            height: 32,
            rgba,
        })
    }
}

#[tokio::test]
async fn test_observe_region_clamps_and_encodes_webp() {
    let observer = Arc::new(MockObserver::new(env_with_window("win-1", "Editor", true)));
    let mut rt = AetherRuntime::new(observer);
    let (tx, _rx) = mpsc::channel(64);
    let mut shells = ShellManager::new(tx);
    let handle = DesktopHandle {
        kind: "mock",
        capture: Arc::new(Mutex::new(Box::new(MockCapture))),
        input: Arc::new(RecordingInput::default()),
    };

    let res = rt
        .execute_action_with_desktop(
            ActionRequest {
                action_id: "act-obs-region".into(),
                principal_id: "mcp-observer".into(),
                session_id: "sess-1".into(),
                task_id: None,
                expected_revision: None,
                preconditions: vec![],
                capability: ActionCapability::DesktopObserve,
                operation: ActionOperation::ObserveRegion {
                    display_idx: 0,
                    bounds: Rect {
                        x: 20,
                        y: 24,
                        width: 40,
                        height: 40,
                    },
                },
                idempotency_key: "idem-obs-1".into(),
                timeout_ms: 1000,
            },
            &mut shells,
            None,
            Some(&handle),
        )
        .await;

    assert_eq!(res.status, ActionStatus::Succeeded);
    assert_eq!(
        res.artifact_bounds,
        Some(Rect {
            x: 20,
            y: 24,
            width: 12,
            height: 8,
        })
    );
    let b64 = res.artifact_webp_b64.expect("webp base64 artifact");
    assert!(!b64.is_empty());
}

#[tokio::test]
async fn test_task_budget_enforcement_in_runtime() {
    let observer = Arc::new(MockObserver::new(env_with_window("win-1", "Editor", true)));
    let mut rt = AetherRuntime::new(observer);
    let (tx, _rx) = mpsc::channel(64);
    let mut shells = ShellManager::new(tx);

    let _ = rt.refresh().await;

    let ts = ts_now();
    // ObserveSnapshot counts as an observation, so set observation budget = 2
    let budget = TaskBudget {
        max_actions: 10,
        max_region_observations: 2,
        timeout_ms: 60_000,
        ..Default::default()
    };
    rt.task_store_mut().create_task(
        "task-budget".into(),
        "agent-a".into(),
        "budgeted task".into(),
        budget,
        ts,
        false,
    );
    rt.task_store_mut()
        .transition("task-budget", TaskState::Running, ts)
        .unwrap();

    // First two observations succeed under budget
    for i in 0..2 {
        let res = rt
            .execute_action(
                ActionRequest {
                    action_id: format!("act-b-{i}"),
                    principal_id: "agent-a".into(),
                    session_id: "sess-1".into(),
                    task_id: Some("task-budget".into()),
                    expected_revision: None,
                    preconditions: vec![],
                    capability: ActionCapability::SemanticObserve,
                    operation: ActionOperation::ObserveSnapshot,
                    idempotency_key: format!("idem-b-{i}"),
                    timeout_ms: 1000,
                },
                &mut shells,
                None,
            )
            .await;
        assert_eq!(
            res.status,
            ActionStatus::Succeeded,
            "observation {i} should succeed"
        );
    }

    // Third observation exceeds budget -> Rejected + task auto-fails
    let res = rt
        .execute_action(
            ActionRequest {
                action_id: "act-b-exceeded".into(),
                principal_id: "agent-a".into(),
                session_id: "sess-1".into(),
                task_id: Some("task-budget".into()),
                expected_revision: None,
                preconditions: vec![],
                capability: ActionCapability::SemanticObserve,
                operation: ActionOperation::ObserveSnapshot,
                idempotency_key: "idem-b-exceeded".into(),
                timeout_ms: 1000,
            },
            &mut shells,
            None,
        )
        .await;
    assert_eq!(res.status, ActionStatus::Rejected);
    assert_eq!(res.error_code.as_deref(), Some("budget_exceeded"));
    assert_eq!(
        rt.task_store().get_task("task-budget").unwrap().state,
        TaskState::Failed
    );
}

#[tokio::test]
async fn test_approval_gating_in_runtime() {
    let observer = Arc::new(MockObserver::new(env_with_window("win-1", "Editor", true)));
    let mut rt = AetherRuntime::new(observer);
    let (tx, _rx) = mpsc::channel(64);
    let mut shells = ShellManager::new(tx);

    let _ = rt.refresh().await;

    let ts = ts_now();
    // Create a task that requires approval with generous budget
    rt.task_store_mut().create_task(
        "task-approval".into(),
        "agent-a".into(),
        "approval-required task".into(),
        TaskBudget {
            max_actions: 100,
            max_region_observations: 100,
            timeout_ms: 300_000,
            ..Default::default()
        },
        ts,
        true,
    );
    rt.task_store_mut()
        .transition("task-approval", TaskState::Running, ts)
        .unwrap();

    // Action against this task triggers auto-approval gating; budget is consumed first,
    // then the approval request transitions the task to WaitingApproval.
    let res = rt
        .execute_action(
            ActionRequest {
                action_id: "act-gated".into(),
                principal_id: "agent-a".into(),
                session_id: "sess-1".into(),
                task_id: Some("task-approval".into()),
                expected_revision: None,
                preconditions: vec![],
                capability: ActionCapability::SemanticObserve,
                operation: ActionOperation::ObserveSnapshot,
                idempotency_key: "idem-gated".into(),
                timeout_ms: 1000,
            },
            &mut shells,
            None,
        )
        .await;
    assert_eq!(res.status, ActionStatus::Rejected);
    assert_eq!(res.error_code.as_deref(), Some("waiting_approval"));
    assert!(res.message.as_ref().unwrap().contains("approval_id"));

    // Task should be in WaitingApproval state
    assert_eq!(
        rt.task_store().get_task("task-approval").unwrap().state,
        TaskState::WaitingApproval
    );

    // Pending approval exists
    assert_eq!(rt.task_store().list_pending_approvals().len(), 1);
    let approval_id = rt.task_store().list_pending_approvals()[0]
        .approval_id
        .clone();

    // Approve it -> task goes back to Running
    rt.task_store_mut()
        .decide_approval(&approval_id, true, ts_now())
        .unwrap();
    assert_eq!(
        rt.task_store().get_task("task-approval").unwrap().state,
        TaskState::Running
    );

    // After approval, a new action with a different idempotency key succeeds
    let res2 = rt
        .execute_action(
            ActionRequest {
                action_id: "act-after-approval".into(),
                principal_id: "agent-a".into(),
                session_id: "sess-1".into(),
                task_id: Some("task-approval".into()),
                expected_revision: None,
                preconditions: vec![],
                capability: ActionCapability::SemanticObserve,
                operation: ActionOperation::ObserveSnapshot,
                idempotency_key: "idem-after-approval".into(),
                timeout_ms: 1000,
            },
            &mut shells,
            None,
        )
        .await;
    // This will also be gated (require_approval is still true), creating another approval
    assert_eq!(res2.status, ActionStatus::Rejected);
    assert_eq!(res2.error_code.as_deref(), Some("waiting_approval"));
}

// ── Sprint 3: Policy denial in runtime ───────────────────────────────

#[tokio::test]
async fn test_policy_denial_in_runtime() {
    let observer = Arc::new(MockObserver::new(env_with_window("win-1", "Editor", true)));
    let mut rt = AetherRuntime::new(observer);
    let (tx, _rx) = mpsc::channel(64);
    let mut shells = ShellManager::new(tx);

    let _ = rt.refresh().await;

    // Set a restrictive policy that blocks DesktopInput
    let mut policy = ExecutionPolicy::default();
    policy
        .allowed_capabilities
        .retain(|c| *c != ActionCapability::DesktopInput);
    rt.set_policy(policy);

    // DesktopInput action should be denied by policy even with a valid lease
    rt.acquire_lease("agent-a", ControlMode::AgentOnly, 10_000)
        .unwrap();
    let res = rt
        .execute_action(
            ActionRequest {
                action_id: "act-policy-deny".into(),
                principal_id: "agent-a".into(),
                session_id: "sess-1".into(),
                task_id: None,
                expected_revision: None,
                preconditions: vec![],
                capability: ActionCapability::DesktopInput,
                operation: ActionOperation::ClickRectCenter {
                    display_idx: 0,
                    bounds: Rect {
                        x: 100,
                        y: 100,
                        width: 80,
                        height: 40,
                    },
                },
                idempotency_key: "idem-policy-deny".into(),
                timeout_ms: 1000,
            },
            &mut shells,
            Some(&RecordingInput::default()),
        )
        .await;
    assert_eq!(res.status, ActionStatus::Rejected);
    assert_eq!(res.error_code.as_deref(), Some("policy_denied"));

    // SemanticObserve should still be allowed
    let res2 = rt
        .execute_action(
            ActionRequest {
                action_id: "act-policy-allow".into(),
                principal_id: "agent-a".into(),
                session_id: "sess-1".into(),
                task_id: None,
                expected_revision: None,
                preconditions: vec![],
                capability: ActionCapability::SemanticObserve,
                operation: ActionOperation::ObserveSnapshot,
                idempotency_key: "idem-policy-allow".into(),
                timeout_ms: 1000,
            },
            &mut shells,
            None,
        )
        .await;
    assert_eq!(res2.status, ActionStatus::Succeeded);
}

#[tokio::test]
async fn test_destructive_command_approval_gate_via_policy() {
    let observer = Arc::new(MockObserver::new(env_with_window("win-1", "Editor", true)));
    let mut rt = AetherRuntime::new(observer);
    let (tx, _rx) = mpsc::channel(64);
    let mut shells = ShellManager::new(tx);

    let _ = rt.refresh().await;

    // Create a task (needed to gate approval) and start it
    let ts = ts_now();
    rt.task_store_mut().create_task(
        "task-destructive".into(),
        "agent-a".into(),
        "destructive cmd task".into(),
        TaskBudget::default(),
        ts,
        false, // require_approval=false (policy will gate instead)
    );
    rt.task_store_mut()
        .transition("task-destructive", TaskState::Running, ts)
        .unwrap();

    // "rm -rf ./build" is destructive, default policy requires approval
    let res = rt
        .execute_action(
            ActionRequest {
                action_id: "act-rm".into(),
                principal_id: "agent-a".into(),
                session_id: "sess-1".into(),
                task_id: Some("task-destructive".into()),
                expected_revision: None,
                preconditions: vec![],
                capability: ActionCapability::TerminalExecute,
                operation: ActionOperation::TerminalCommand {
                    shell_id: "sh-1".into(),
                    command: "rm -rf ./build".into(),
                },
                idempotency_key: "idem-rm".into(),
                timeout_ms: 1000,
            },
            &mut shells,
            None,
        )
        .await;
    assert_eq!(res.status, ActionStatus::Rejected);
    assert_eq!(res.error_code.as_deref(), Some("waiting_approval"));
    assert_eq!(
        rt.task_store().get_task("task-destructive").unwrap().state,
        TaskState::WaitingApproval
    );
}

#[tokio::test]
async fn test_invoke_semantic_element_in_runtime() {
    let observer = Arc::new(MockObserver::new(env_with_window("win-1", "Editor", true)));
    let mut rt = AetherRuntime::new(observer);
    let (tx, _rx) = mpsc::channel(64);
    let mut shells = ShellManager::new(tx);
    let input = RecordingInput::default();

    let _ = rt.refresh().await;

    // Acquire lease for DesktopInput (SemanticAction also needs it for clicking)
    rt.acquire_lease("agent-a", ControlMode::AgentOnly, 10_000)
        .unwrap();

    // InvokeSemanticElement by node_id — the mock has "btn-submit" enabled with bounds
    let res = rt
        .execute_action(
            ActionRequest {
                action_id: "act-invoke".into(),
                principal_id: "agent-a".into(),
                session_id: "sess-1".into(),
                task_id: None,
                expected_revision: Some(2),
                preconditions: vec![],
                capability: ActionCapability::SemanticAction,
                operation: ActionOperation::InvokeSemanticElement {
                    node_id: "btn-submit".into(),
                    action: "click".into(),
                },
                idempotency_key: "idem-invoke".into(),
                timeout_ms: 1000,
            },
            &mut shells,
            Some(&input),
        )
        .await;
    assert_eq!(res.status, ActionStatus::Succeeded);
    assert!(res.verification.verified);
    // Should have generated mouse events (move + down + up)
    assert_eq!(input.events.lock().unwrap().len(), 3);

    // InvokeSemanticElement with non-existent node_id -> Failed
    let res2 = rt
        .execute_action(
            ActionRequest {
                action_id: "act-invoke-missing".into(),
                principal_id: "agent-a".into(),
                session_id: "sess-1".into(),
                task_id: None,
                expected_revision: Some(2),
                preconditions: vec![],
                capability: ActionCapability::SemanticAction,
                operation: ActionOperation::InvokeSemanticElement {
                    node_id: "nonexistent".into(),
                    action: "click".into(),
                },
                idempotency_key: "idem-invoke-missing".into(),
                timeout_ms: 1000,
            },
            &mut shells,
            Some(&input),
        )
        .await;
    assert_eq!(res2.status, ActionStatus::Failed);
    assert_eq!(res2.error_code.as_deref(), Some("node_not_found"));
}
