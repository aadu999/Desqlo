use std::time::Duration;

use aether_mcp::{AetherMcpServer, ClientConfig, tool_definitions};
use desqlo_agent::{AgentConfig, AgentRuntime, enroll_agent};
use desqlo_server::{AppState, Database, ServerConfig, build_app_router, cli};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::TcpListener;

async fn rpc(srv: &mut AetherMcpServer, id: u64, method: &str, params: Value) -> Value {
    srv.handle_rpc(json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    }))
    .await
    .expect("JSON-RPC response expected")
}

async fn call_tool(
    srv: &mut AetherMcpServer,
    id: u64,
    name: &str,
    arguments: Value,
) -> (bool, Value) {
    let resp = rpc(
        srv,
        id,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    )
    .await;
    let res = &resp["result"];
    let is_err = res["isError"].as_bool().unwrap_or(false);
    let text = res["content"][0]["text"].as_str().unwrap_or("");
    let parsed = serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_string()));
    (is_err, parsed)
}

#[tokio::test]
async fn test_mcp_e2ee_roundtrip_tools_and_error_recovery() {
    exercise_profile(desqlo_agent::session::HostProfile::TrustedOperator, false).await;
}

#[tokio::test]
async fn observer_permits_observation_and_denies_control() {
    exercise_profile(desqlo_agent::session::HostProfile::Observer, false).await;
}

#[tokio::test]
async fn local_observer_restricts_a_trusted_operator_host() {
    exercise_profile(desqlo_agent::session::HostProfile::TrustedOperator, true).await;
}

async fn exercise_profile(profile: desqlo_agent::session::HostProfile, fleet: bool) {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("desqlo.db");
    let db = Database::open(&db_path).await.unwrap();
    cli::init_admin(&db, "admin", "mcp-test-pass")
        .await
        .unwrap();
    let token = cli::add_device(&db, "mcp-host").await.unwrap();

    let state = AppState::new(
        db,
        ServerConfig {
            listen_addr: "127.0.0.1:0".parse().unwrap(),
            db_path,
            rp_id: "localhost".into(),
            rp_origin: "http://localhost:8090".into(),
            require_stepup: false,
        },
    )
    .unwrap();
    let app = build_app_router(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_handle = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let cfg_path = dir.path().join("agent.json");
    let srv_url = format!("http://{addr}");
    let u = srv_url.clone();
    let t = token.clone();
    let cp = cfg_path.clone();
    let enroll_out = tokio::task::spawn_blocking(move || {
        let e = enroll_agent(&u, &t, Some("mcp-host"))?;
        e.config.save(&cp)?;
        Ok::<_, anyhow::Error>(e)
    })
    .await
    .unwrap()
    .unwrap();

    let cfg = AgentConfig::load(&cfg_path).unwrap();
    let agent = AgentRuntime::with_profile(cfg, cfg_path, false, profile).unwrap();
    let agent_handle = tokio::spawn(async move {
        let _ = agent.run_forever().await;
    });

    let mut config = ClientConfig {
        server_url: srv_url,
        username: "admin".into(),
        password: "mcp-test-pass".into(),
        expected_fingerprint: None,
    };
    let mut mcp = if fleet {
        let data = json!([{"device_id": enroll_out.config.device_id, "fingerprint": enroll_out.fingerprint,"revision":"a".repeat(40),"required_suites":["unit"]}]);
        AetherMcpServer::with_fleet(
            config,
            aether_mcp::FleetPolicy::parse(&data.to_string()).unwrap(),
        )
        .unwrap()
    } else {
        config.expected_fingerprint = Some(enroll_out.fingerprint.clone());
        AetherMcpServer::new(config)
    };

    // 1. initialize & tools/list
    let init = rpc(&mut mcp, 1, "initialize", json!({})).await;
    assert_eq!(init["result"]["serverInfo"]["name"], "aether-mcp");

    let list_tools = rpc(&mut mcp, 2, "tools/list", json!({})).await;
    assert_eq!(
        list_tools["result"]["tools"].as_array().unwrap().len(),
        tool_definitions().len()
    );

    // 2. Wait for agent to come online via MCP list_devices tool
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let (err, devs) = call_tool(&mut mcp, 3, "list_devices", json!({})).await;
            assert!(!err, "list_devices error: {devs}");
            if devs["devices"][0]["online"].as_bool() == Some(true) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("agent should appear online in list_devices");
    let (err, report) = call_tool(&mut mcp, 99, "fleet_alerts", json!({})).await;
    assert!(!err, "{report}");
    assert_eq!(report["checked"], 1);
    assert_eq!(report["affected"], json!([]));
    let (err, gate) = call_tool(&mut mcp, 100, "rollout_gate", json!({})).await;
    if fleet {
        assert!(!err, "{gate}");
        assert_eq!(gate["ready_for_review"], false);
        assert_eq!(gate["blockers"][0]["reason"], "missing");
    } else {
        assert!(err);
    }

    // 3. Error before connect_device gives self-healing recovery hint
    let (err_no_conn, msg) = call_tool(&mut mcp, 4, "get_environment", json!({})).await;
    assert!(err_no_conn);
    assert!(msg.as_str().unwrap().contains("connect_device"));

    // 4. connect_device establishes E2EE + pins fingerprint + negotiates extensions
    let (err_conn, conn_res) = call_tool(
        &mut mcp,
        5,
        "connect_device",
        json!({ "device_id": enroll_out.config.device_id }),
    )
    .await;
    assert!(!err_conn, "connect failed: {conn_res}");
    assert_eq!(conn_res["connected"], json!(true));
    assert!(
        conn_res["extensions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "aether.semantic.v1")
    );

    // A denied switch must leave the authenticated session intact.
    let (denied, _) = call_tool(
        &mut mcp,
        40,
        "connect_device",
        json!({
            "device_id": enroll_out.config.device_id, "expected_fingerprint":"untrusted"
        }),
    )
    .await;
    assert!(denied);
    if fleet {
        let (denied, _) = call_tool(
            &mut mcp,
            41,
            "connect_device",
            json!({
                "device_id":"unlisted", "expected_fingerprint":enroll_out.fingerprint
            }),
        )
        .await;
        assert!(denied);
    }

    // 5. get_environment & query_accessibility work over E2EE
    let (err_env, env_res) = call_tool(&mut mcp, 6, "get_environment", json!({})).await;
    assert!(!err_env, "get_environment failed: {env_res}");
    let rev = env_res["revision"].as_u64().unwrap();
    assert!(rev >= 1);

    // 6. execute_action: stale revision returns PreconditionFailed, current ObserveSnapshot succeeds
    let (err_act_stale, stale_res) = call_tool(
        &mut mcp,
        7,
        "execute_action",
        json!({
            "principal_id": "mcp-test",
            "expected_revision": rev + 99,
            "operation": "observe_snapshot"
        }),
    )
    .await;
    assert!(!err_act_stale);
    assert_eq!(stale_res["status"], json!("precondition_failed"));

    let (err_act_ok, ok_res) = call_tool(
        &mut mcp,
        8,
        "execute_action",
        json!({
            "principal_id": "mcp-test",
            "expected_revision": rev,
            "operation": "observe_snapshot"
        }),
    )
    .await;
    assert!(!err_act_ok);
    assert_eq!(ok_res["status"], json!("succeeded"));

    if fleet {
        assert_eq!(conn_res["observer"], true);
        for (name, args) in [
            ("list_files", json!({})),
            (
                "focus_window",
                json!({"window_id":"example", "expected_revision":rev}),
            ),
            (
                "execute_action",
                json!({"principal_id":"test","operation":"type_text","text":"example","expected_revision":rev}),
            ),
        ] {
            let (err, result) = call_tool(&mut mcp, 42, name, args).await;
            assert!(
                err && result.as_str().unwrap().contains("observer"),
                "{name} {result}"
            );
        }
        agent_handle.abort();
        server_handle.abort();
        return;
    }
    if profile == desqlo_agent::session::HostProfile::Observer {
        let (err, result) = call_tool(
            &mut mcp,
            9,
            "focus_window",
            json!({
                "window_id": "example", "expected_revision": rev
            }),
        )
        .await;
        assert!(!err, "{result}");
        assert_eq!(result["error_code"], "policy_denied");
        assert_eq!(conn_res["observer"], true);
        let (err, result) = call_tool(&mut mcp, 10, "list_files", json!({})).await;
        assert!(err && result.as_str().unwrap().contains("observer mode"));
        agent_handle.abort();
        server_handle.abort();
        return;
    }

    // 7. write_file / read_file / terminal_execute over E2EE
    let target_file = dir.path().join("mcp-test-note.txt");
    let (err_w, _) = call_tool(
        &mut mcp,
        9,
        "write_file",
        json!({ "path": target_file.to_string_lossy(), "content": "HELLO_AETHER_MCP\n" }),
    )
    .await;
    assert!(!err_w);

    let (err_r, read_res) = call_tool(
        &mut mcp,
        10,
        "read_file",
        json!({ "path": target_file.to_string_lossy() }),
    )
    .await;
    assert!(!err_r);
    assert_eq!(read_res["utf8_text"], json!("HELLO_AETHER_MCP\n"));

    let (err_sh, sh_res) = call_tool(
        &mut mcp,
        11,
        "terminal_execute",
        json!({ "command": "echo MCP_SHELL_PASS", "collect_ms": 500 }),
    )
    .await;
    assert!(!err_sh);
    assert!(
        sh_res["output"]
            .as_str()
            .unwrap()
            .contains("MCP_SHELL_PASS"),
        "output={sh_res}"
    );

    // 8. create_task: create a budget-bounded task on the agent
    let (err_task, task_res) = call_tool(
        &mut mcp,
        12,
        "create_task",
        json!({
            "task_id": "mcp-task-1",
            "principal_id": "mcp-test",
            "description": "automated test task",
            "max_actions": 10,
            "timeout_ms": 60000,
        }),
    )
    .await;
    assert!(!err_task, "create_task error: {task_res}");
    assert_eq!(task_res["task_id"], json!("mcp-task-1"));
    assert_eq!(task_res["state"], json!("queued"));

    // 9. get_task_status: query the task we just created
    let (err_status, status_res) = call_tool(
        &mut mcp,
        13,
        "get_task_status",
        json!({ "task_id": "mcp-task-1" }),
    )
    .await;
    assert!(!err_status, "get_task_status error: {status_res}");
    assert_eq!(status_res["task_id"], json!("mcp-task-1"));
    assert_eq!(status_res["state"], json!("queued"));

    for (state, expected) in [("running", "succeeded"), ("cancelled", "failed")] {
        let (err, task) = call_tool(
            &mut mcp,
            30,
            "update_task",
            json!({"task_id":"mcp-task-1","state":state}),
        )
        .await;
        assert!(!err, "{task}");
        assert_eq!(task["state"], state);
        let (err, result) = call_tool(
            &mut mcp,
            31,
            "execute_action",
            json!({
                "task_id":"mcp-task-1", "principal_id":"mcp-test", "operation":"observe_snapshot"
            }),
        )
        .await;
        assert!(!err, "{result}");
        assert_eq!(result["status"], expected);
        if state == "cancelled" {
            assert_eq!(result["error_code"], "task_inactive");
        }
    }

    // 10. subscribe_events + poll_events: subscribe then poll with short timeout
    let (err_sub, sub_res) = call_tool(&mut mcp, 14, "subscribe_events", json!({})).await;
    assert!(!err_sub, "subscribe_events error: {sub_res}");
    assert_eq!(sub_res["subscribed"], json!(true));

    let (err_poll, poll_res) =
        call_tool(&mut mcp, 15, "poll_events", json!({ "timeout_ms": 100 })).await;
    assert!(!err_poll, "poll_events error: {poll_res}");
    assert!(poll_res["count"].as_u64().is_some());

    // 11. focus_window: requires a lease before target lookup
    let (err_fw, fw_res) = call_tool(
        &mut mcp,
        17,
        "focus_window",
        json!({ "window_id": "nonexistent-win" }),
    )
    .await;
    assert!(!err_fw);
    assert_eq!(fw_res["status"], json!("lease_denied"));
    assert_eq!(fw_res["error_code"], json!("lease_denied"));

    // 12. click_element: also requires a lease
    let (err_ce, ce_res) = call_tool(
        &mut mcp,
        18,
        "click_element",
        json!({ "node_id": "nonexistent-node" }),
    )
    .await;
    assert!(!err_ce);
    assert_eq!(ce_res["status"], json!("lease_denied"));
    assert_eq!(ce_res["error_code"], json!("lease_denied"));

    // 13. list_approvals: returns without error
    let (err_la, la_res) = call_tool(&mut mcp, 19, "list_approvals", json!({})).await;
    assert!(!err_la, "list_approvals error: {la_res}");
    assert_eq!(la_res["approvals"], json!([]));

    // 14. decide_approval: attempting to decide a nonexistent approval returns error
    let (err_da, da_res) = call_tool(
        &mut mcp,
        20,
        "decide_approval",
        json!({ "approval_id": "nonexistent", "approved": true }),
    )
    .await;
    assert!(err_da, "decide_approval should fail for nonexistent id");
    assert!(
        da_res.as_str().unwrap_or("").contains("unknown tool"),
        "unexpected: {da_res}"
    );

    let (err_close, _) = call_tool(&mut mcp, 21, "close_session", json!({})).await;
    assert!(!err_close);

    agent_handle.abort();
    server_handle.abort();
}
