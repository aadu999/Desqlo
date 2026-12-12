use aether_state::{
    ActionCapability, ActionOperation, ActionRequest, ActionResult, ActionStatus, BudgetExceeded,
    ControlLease, ControlMode, EnvironmentGraph, ExecutionPolicy, IdempotencyJournal, LeaseError,
    PolicyVerdict, Precondition, PreconditionFailure, Provenance, Rect, SemanticNode,
    SemanticQuery, TaskBudget, TaskState, TaskStore, TaskStoreError, VerificationEvidence,
    WindowInfo, check_preconditions,
};

fn sample_window(id: &str, focused: bool) -> WindowInfo {
    WindowInfo {
        id: id.to_string(),
        app_id: "org.gnome.Terminal".to_string(),
        title: "Terminal".to_string(),
        bounds: Rect {
            x: 0,
            y: 0,
            width: 1200,
            height: 800,
        },
        focused,
        pid: Some(4242),
        display_idx: Some(0),
    }
}

fn sample_button(id: &str, window_id: &str, enabled: bool) -> SemanticNode {
    SemanticNode {
        id: id.to_string(),
        window_id: window_id.to_string(),
        role: "push_button".to_string(),
        name: "Deploy Release".to_string(),
        value: None,
        bounds: Some(Rect {
            x: 100,
            y: 200,
            width: 140,
            height: 36,
        }),
        focused: false,
        enabled,
        actions: vec!["click".to_string()],
        parent_id: None,
    }
}

#[test]
fn test_action_rejects_stale_revision_and_focus_mismatch() {
    let mut graph = EnvironmentGraph::new();
    let delta = graph.apply_observation(
        Some("org.gnome.Terminal".into()),
        Some("w1".into()),
        vec![sample_window("w1", true)],
        vec![sample_button("btn-1", "w1", true)],
        1000,
        Provenance::Accessibility,
    );
    assert_eq!(delta.to_revision.0, 2);

    // Identical observation must not bump revision
    let noop = graph.apply_observation(
        Some("org.gnome.Terminal".into()),
        Some("w1".into()),
        vec![sample_window("w1", true)],
        vec![sample_button("btn-1", "w1", true)],
        1050,
        Provenance::Accessibility,
    );
    assert_eq!(noop.to_revision.0, 2);

    // Simulate user switching window before stale action executes
    let switched = graph.apply_observation(
        Some("firefox".into()),
        Some("w2".into()),
        vec![sample_window("w1", false), sample_window("w2", true)],
        vec![sample_button("btn-1", "w1", false)],
        1100,
        Provenance::Accessibility,
    );
    assert_eq!(switched.to_revision.0, 3);
    assert_eq!(switched.focused_window_changed, Some(Some("w2".into())));

    let snap = graph.snapshot();
    assert_eq!(
        check_preconditions(Some(2), &[], &snap),
        Err(PreconditionFailure::RevisionMismatch {
            expected: 2,
            actual: 3
        })
    );
    assert_eq!(
        check_preconditions(
            None,
            &[Precondition::FocusedWindowId {
                window_id: "w1".into()
            }],
            &snap
        ),
        Err(PreconditionFailure::FocusMismatch {
            expected: "w1".into(),
            actual: Some("w2".into())
        })
    );
    assert_eq!(
        check_preconditions(
            Some(3),
            &[Precondition::ElementEnabled {
                window_id: "w1".into(),
                node_id: "btn-1".into()
            }],
            &snap
        ),
        Err(PreconditionFailure::ElementUnavailable {
            window_id: "w1".into(),
            node_id: "btn-1".into()
        })
    );
    assert!(
        check_preconditions(
            Some(3),
            &[Precondition::FocusedWindowId {
                window_id: "w2".into()
            }],
            &snap
        )
        .is_ok()
    );
}

#[test]
fn test_idempotency_journal_deduplicates_and_bounds_fifo() {
    let mut journal = IdempotencyJournal::new(2);
    let make = |id: &str, rev: u64| ActionResult {
        action_id: id.into(),
        status: ActionStatus::Succeeded,
        outcome_revision: rev,
        error_code: None,
        message: None,
        verification: VerificationEvidence {
            verified: true,
            provenance: Provenance::Accessibility,
            detail: "ok".into(),
        },
        observed_effects: vec!["clicked".into()],
        artifact_webp_b64: None,
        artifact_bounds: None,
    };

    journal.record("k1", [0; 32], make("a1", 2));
    journal.record("k2", [0; 32], make("a2", 3));
    assert_eq!(journal.get("k1", [0; 32]).unwrap().unwrap().action_id, "a1");

    assert!(journal.get("k2", [1; 32]).is_err());
    journal.record("k2", [1; 32], make("different", 99));
    assert_eq!(journal.get("k2", [0; 32]).unwrap().unwrap().action_id, "a2");

    // Adding k3 evicts oldest k1 cleanly
    journal.record("k3", [0; 32], make("a3", 4));
    assert_eq!(journal.len(), 2);
    assert!(journal.get("k1", [0; 32]).unwrap().is_none());
    assert_eq!(journal.get("k2", [0; 32]).unwrap().unwrap().action_id, "a2");
    assert_eq!(journal.get("k3", [0; 32]).unwrap().unwrap().action_id, "a3");
    let mut large = make("a4", 5);
    large.artifact_webp_b64 = Some("x".repeat(16 * 1024 * 1024));
    journal.record("k4", [0; 32], large);
    assert!(matches!(
        journal.get("k3", [0; 32]),
        Err(aether_state::journal::RetryError::ResultExpired)
    ));
    assert!(journal.get("k4", [0; 32]).is_err());
}

#[test]
fn test_human_takeover_revokes_agent_lease() {
    let mut lease = ControlLease::new();
    assert!(!lease.can_inject_agent_input("agent-1", 100));

    lease
        .acquire_agent("agent-1", ControlMode::AgentOnly, 100, 5_000)
        .unwrap();
    assert!(lease.can_inject_agent_input("agent-1", 1_000));
    assert!(!lease.can_inject_agent_input("agent-1", 6_000));

    // Another agent cannot steal active lease
    assert_eq!(
        lease.acquire_agent("agent-2", ControlMode::AgentOnly, 1_000, 1_000),
        Err(LeaseError::HeldByOtherAgent("agent-1".into()))
    );

    // Human takeover revokes agent input immediately
    lease.human_takeover("owner");
    assert_eq!(lease.mode, ControlMode::HumanOnly);
    assert!(!lease.can_inject_agent_input("agent-1", 1_000));
    let _cap = ActionCapability::DesktopInput;
}

#[test]
fn test_semantic_query_caps_results_and_provenance_firewall() {
    let mut graph = EnvironmentGraph::new();
    let mut nodes = Vec::new();
    for i in 0..300u32 {
        nodes.push(SemanticNode {
            id: format!("n-{i:03}"),
            window_id: "w1".into(),
            role: if i % 2 == 0 {
                "push_button".into()
            } else {
                "label".into()
            },
            name: format!("Item {i}"),
            value: None,
            bounds: None,
            focused: false,
            enabled: true,
            actions: vec![],
            parent_id: None,
        });
    }
    graph.apply_observation(
        Some("app".into()),
        Some("w1".into()),
        vec![sample_window("w1", true)],
        nodes,
        10,
        Provenance::Accessibility,
    );

    let capped = graph.query(&SemanticQuery {
        max_nodes: 9999,
        ..Default::default()
    });
    assert_eq!(capped.len(), 256);

    let filtered = graph.query(&SemanticQuery {
        role: Some("PUSH_BUTTON".into()),
        name_contains: Some("item 20".into()),
        max_nodes: 50,
        ..Default::default()
    });
    assert!(!filtered.is_empty());
    assert!(filtered.iter().all(|n| n.role == "push_button"));

    assert!(!Provenance::Accessibility.is_trusted_policy_input());
    assert!(!Provenance::Terminal.is_trusted_policy_input());
    assert!(Provenance::HostNative.is_trusted_policy_input());
    assert!(!Provenance::Inferred.is_authoritative());
    assert!(Provenance::VisualCapture.is_authoritative());
}

#[test]
fn test_task_budget_exhaustion() {
    let mut budget = TaskBudget {
        max_actions: 2,
        max_region_observations: 1,
        timeout_ms: 5000,
        ..Default::default()
    };
    budget.start(1000);

    assert!(budget.consume_action().is_ok());
    assert!(budget.consume_action().is_ok());
    assert_eq!(
        budget.consume_action(),
        Err(BudgetExceeded::MaxActions { used: 3, limit: 2 })
    );

    assert!(budget.consume_observation().is_ok());
    assert_eq!(
        budget.consume_observation(),
        Err(BudgetExceeded::MaxRegionObservations { used: 2, limit: 1 })
    );

    assert!(budget.check_timeout(5999).is_ok());
    assert_eq!(
        budget.check_timeout(6001),
        Err(BudgetExceeded::Timeout {
            elapsed_ms: 5001,
            limit_ms: 5000,
        })
    );
}

#[test]
fn test_task_store_lifecycle_and_bounded_fifo() {
    let mut store = TaskStore::new(3);

    store.create_task(
        "t1".into(),
        "agent-1".into(),
        "first task".into(),
        TaskBudget::default(),
        100,
        false,
    );
    store.create_task(
        "t2".into(),
        "agent-1".into(),
        "second task".into(),
        TaskBudget::default(),
        200,
        false,
    );
    store.create_task(
        "t3".into(),
        "agent-1".into(),
        "third task".into(),
        TaskBudget::default(),
        300,
        false,
    );

    assert_eq!(store.list_tasks().len(), 3);
    assert_eq!(store.get_task("t1").unwrap().state, TaskState::Queued);

    // Adding a 4th task evicts the oldest (t1)
    store.create_task(
        "t4".into(),
        "agent-1".into(),
        "fourth task".into(),
        TaskBudget::default(),
        400,
        false,
    );
    assert!(store.get_task("t1").is_none());
    assert_eq!(store.list_tasks().len(), 3);

    // Transition: Queued -> Running
    let task = store.transition("t2", TaskState::Running, 500).unwrap();
    assert_eq!(task.state, TaskState::Running);
    assert!(task.budget.started_at_ms.is_some());

    // Transition: Running -> Completed
    let task = store.transition("t2", TaskState::Completed, 600).unwrap();
    assert_eq!(task.state, TaskState::Completed);

    // Invalid transition: Queued -> Completed
    let err = store.transition("t3", TaskState::Completed, 700);
    assert!(matches!(
        err,
        Err(TaskStoreError::InvalidTransition {
            from: TaskState::Queued,
            to: TaskState::Completed,
        })
    ));
}

#[test]
fn test_task_store_budget_enforcement() {
    let mut store = TaskStore::new(16);
    let budget = TaskBudget {
        max_actions: 2,
        max_region_observations: 1,
        timeout_ms: 60_000,
        ..Default::default()
    };
    store.create_task(
        "t1".into(),
        "agent".into(),
        "budgeted task".into(),
        budget,
        100,
        false,
    );
    store.transition("t1", TaskState::Running, 100).unwrap();

    assert!(store.check_and_consume_budget("t1", false, 200).is_ok());
    assert!(store.check_and_consume_budget("t1", false, 300).is_ok());
    // Third action exceeds budget; task auto-transitions to Failed
    let err = store.check_and_consume_budget("t1", false, 400);
    assert!(matches!(err, Err(TaskStoreError::BudgetExceeded(_))));
    assert_eq!(store.get_task("t1").unwrap().state, TaskState::Failed);
}

#[test]
fn test_approval_request_grant_and_deny() {
    let mut store = TaskStore::new(16);

    // Task that requires approval
    store.create_task(
        "t1".into(),
        "agent".into(),
        "dangerous task".into(),
        TaskBudget::default(),
        100,
        true,
    );
    store.transition("t1", TaskState::Running, 100).unwrap();

    // Request approval -> task transitions to WaitingApproval
    let req = store
        .request_approval(
            "appr-1".into(),
            "t1".into(),
            "act-1".into(),
            "agent".into(),
            "Delete production DB".into(),
            200,
        )
        .unwrap();
    assert_eq!(req.decision, None);
    assert_eq!(
        store.get_task("t1").unwrap().state,
        TaskState::WaitingApproval
    );
    assert_eq!(store.list_pending_approvals().len(), 1);

    // Grant approval -> task transitions back to Running
    let (approval, task) = store.decide_approval("appr-1", true, 300).unwrap();
    assert_eq!(approval.decision, Some(true));
    assert_eq!(task.state, TaskState::Running);
    assert!(store.list_pending_approvals().is_empty());

    // Create another approval and deny it
    store
        .request_approval(
            "appr-2".into(),
            "t1".into(),
            "act-2".into(),
            "agent".into(),
            "Format disk".into(),
            400,
        )
        .unwrap();
    let (approval, task) = store.decide_approval("appr-2", false, 500).unwrap();
    assert_eq!(approval.decision, Some(false));
    assert_eq!(task.state, TaskState::Failed);

    // Cannot decide an already-decided approval
    let err = store.decide_approval("appr-2", true, 600);
    assert!(matches!(
        err,
        Err(TaskStoreError::ApprovalAlreadyDecided { .. })
    ));
}

#[test]
fn test_task_not_found_errors() {
    let mut store = TaskStore::new(16);
    assert!(matches!(
        store.transition("missing", TaskState::Running, 100),
        Err(TaskStoreError::NotFound { .. })
    ));
    assert!(matches!(
        store.check_and_consume_budget("missing", false, 100),
        Err(TaskStoreError::NotFound { .. })
    ));
}

// ── Sprint 3: ExecutionPolicy tests ──────────────────────────────────

fn make_terminal_request(command: &str) -> ActionRequest {
    ActionRequest {
        action_id: "act-policy".into(),
        principal_id: "agent".into(),
        session_id: "s1".into(),
        task_id: None,
        expected_revision: None,
        preconditions: vec![],
        capability: ActionCapability::TerminalExecute,
        operation: ActionOperation::TerminalCommand {
            shell_id: "sh-1".into(),
            command: command.into(),
        },
        idempotency_key: "k-policy".into(),
        timeout_ms: 1000,
    }
}

#[test]
fn test_policy_allowed_roots() {
    let mut policy = ExecutionPolicy::default();
    // Empty roots allow everything
    assert!(policy.check_path("/tmp/anything").is_ok());

    // Restrict to /tmp only
    policy.allowed_roots = vec!["/tmp".into()];
    assert!(policy.check_path("/tmp/subdir/file.txt").is_ok());
    assert!(
        policy.check_path("/etc/passwd").is_err(),
        "paths outside allowed roots must be rejected"
    );
    // Traversal attempt: /tmp/../etc/passwd normalizes outside /tmp
    assert!(
        policy.check_path("/tmp/../etc/passwd").is_err(),
        "traversal escaping allowed root must be rejected"
    );
}

#[test]
fn test_policy_blocked_shell_prefixes() {
    let policy = ExecutionPolicy::default();

    // Blocked prefixes deny cleanly
    let req = make_terminal_request("rm -rf / --no-preserve-root");
    assert!(matches!(policy.evaluate(&req), PolicyVerdict::Deny { .. }));

    let req = make_terminal_request("mkfs.ext4 /dev/sda1");
    assert!(matches!(policy.evaluate(&req), PolicyVerdict::Deny { .. }));

    let req = make_terminal_request("dd if=/dev/zero of=/dev/sda");
    assert!(matches!(policy.evaluate(&req), PolicyVerdict::Deny { .. }));

    let req = make_terminal_request("shutdown -h now");
    assert!(matches!(policy.evaluate(&req), PolicyVerdict::Deny { .. }));

    // Safe commands are allowed
    let req = make_terminal_request("ls -la /tmp");
    assert_eq!(policy.evaluate(&req), PolicyVerdict::Allow);

    let req = make_terminal_request("echo hello");
    assert_eq!(policy.evaluate(&req), PolicyVerdict::Allow);
}

#[test]
fn test_policy_destructive_approval_requirement() {
    let policy = ExecutionPolicy::default();

    let req = make_terminal_request("rm -rf ./build");
    assert!(
        matches!(policy.evaluate(&req), PolicyVerdict::RequireApproval { .. }),
        "destructive commands should require approval"
    );

    let req = make_terminal_request("DROP TABLE users;");
    assert!(matches!(
        policy.evaluate(&req),
        PolicyVerdict::RequireApproval { .. }
    ));

    // With require_approval_for_destructive = false, destructive commands are allowed
    let permissive = ExecutionPolicy {
        require_approval_for_destructive: false,
        ..ExecutionPolicy::default()
    };
    let req = make_terminal_request("rm -rf ./build");
    assert_eq!(permissive.evaluate(&req), PolicyVerdict::Allow);
}

#[test]
fn test_policy_capability_deny() {
    let mut policy = ExecutionPolicy::default();
    // Remove DesktopInput from allowed
    policy
        .allowed_capabilities
        .retain(|c| *c != ActionCapability::DesktopInput);

    let req = ActionRequest {
        action_id: "act-cap".into(),
        principal_id: "agent".into(),
        session_id: "s1".into(),
        task_id: None,
        expected_revision: None,
        preconditions: vec![],
        capability: ActionCapability::DesktopInput,
        operation: ActionOperation::ClickRectCenter {
            display_idx: 0,
            bounds: Rect {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            },
        },
        idempotency_key: "k-cap".into(),
        timeout_ms: 1000,
    };
    assert!(
        matches!(policy.evaluate(&req), PolicyVerdict::Deny { .. }),
        "denied capabilities must produce Deny"
    );
}

// ── Sprint 3: FocusWindow & InvokeSemanticElement serde roundtrip ────

#[test]
fn test_focus_window_serde_roundtrip() {
    let op = ActionOperation::FocusWindow {
        window_id: "win-42".into(),
    };
    let json = serde_json::to_string(&op).unwrap();
    let roundtrip: ActionOperation = serde_json::from_str(&json).unwrap();
    assert_eq!(op, roundtrip);
    assert!(json.contains("\"op\":\"focus_window\""));
}

#[test]
fn test_invoke_semantic_element_serde_roundtrip() {
    let op = ActionOperation::InvokeSemanticElement {
        node_id: "btn-submit".into(),
        action: "click".into(),
    };
    let json = serde_json::to_string(&op).unwrap();
    let roundtrip: ActionOperation = serde_json::from_str(&json).unwrap();
    assert_eq!(op, roundtrip);
    assert!(json.contains("\"op\":\"invoke_semantic_element\""));
}

#[test]
fn test_policy_verdict_serde_roundtrip() {
    let verdicts = vec![
        PolicyVerdict::Allow,
        PolicyVerdict::RequireApproval {
            reason: "needs human ok".into(),
        },
        PolicyVerdict::Deny {
            reason: "blocked".into(),
        },
    ];
    for v in &verdicts {
        let json = serde_json::to_string(v).unwrap();
        let rt: PolicyVerdict = serde_json::from_str(&json).unwrap();
        assert_eq!(v, &rt);
    }
}
