//! Optional machine-readable events for a local log collector. No network sink.
use desqlo_proto::monitor::{evaluate, parse_runs};
use desqlo_server::{AppState, unix_now_secs};
use serde_json::json;
use std::collections::BTreeSet;
use std::time::Duration;

pub async fn run(state: AppState) {
    let mut previous = BTreeSet::new();
    let mut failed = false;
    loop {
        tokio::time::sleep(Duration::from_secs(15)).await;
        let Ok(devices) = state.db.list_devices().await else {
            if !failed {
                eprintln!("{}", json!({"event":"fleet_monitor_unavailable"}));
            }
            failed = true;
            continue;
        };
        if failed {
            eprintln!("{}", json!({"event":"fleet_monitor_restored"}));
        }
        failed = false;
        let now = unix_now_secs();
        let mut active = BTreeSet::new();
        for d in devices {
            let runs = d
                .summary
                .as_deref()
                .and_then(parse_runs)
                .unwrap_or_default();
            for alert in evaluate(
                state.online_devices.contains_key(&d.id),
                d.quarantined,
                d.last_seen_at,
                &runs,
                now,
            ) {
                active.insert((d.id.clone(), alert));
            }
        }
        for (event, delta) in [
            ("fleet_opened", active.difference(&previous)),
            ("fleet_cleared", previous.difference(&active)),
        ] {
            for (id, alert) in delta {
                eprintln!(
                    "{}",
                    json!({"at":now,"event":event,"device_id":id,"alert":alert})
                );
            }
        }
        previous = active;
    }
}
