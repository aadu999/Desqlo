use aether_state::{
    ActionCapability, ActionResult, ActionStatus, ControlLease, ControlMode, EnvironmentGraph,
    IdempotencyJournal, LeaseError, Precondition, PreconditionFailure, Provenance, Rect,
    SemanticNode, SemanticQuery, VerificationEvidence, WindowInfo, check_preconditions,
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

    journal.record("k1", make("a1", 2));
    journal.record("k2", make("a2", 3));
    assert_eq!(journal.get("k1").unwrap().action_id, "a1");

    // Adding k3 evicts oldest k1 cleanly
    journal.record("k3", make("a3", 4));
    assert_eq!(journal.len(), 2);
    assert!(journal.get("k1").is_none());
    assert_eq!(journal.get("k2").unwrap().action_id, "a2");
    assert_eq!(journal.get("k3").unwrap().action_id, "a3");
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
