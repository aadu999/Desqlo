//! Durable incident transitions. Machine-readable logging remains opt-in.
use desqlo_proto::monitor::TestRun;
use desqlo_proto::monitor::{evaluate, parse_runs};
use desqlo_server::{AppState, Database, unix_now_secs};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

type Alerts = BTreeSet<(String, String)>;

type Failures = BTreeMap<(String, String), TestRun>;

async fn record(
    db: &Database,
    active: &Alerts,
    now: i64,
    failures: &Failures,
) -> Result<(), sqlx::Error> {
    let previous: Alerts = sqlx::query_as::<_, (String, String)>(
        "SELECT device_id,alert FROM fleet_incidents WHERE cleared IS NULL",
    )
    .fetch_all(db.pool())
    .await?
    .into_iter()
    .collect();
    if previous == *active {
        return Ok(());
    }
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    for key in active.difference(&previous) {
        let (id, alert) = key;
        // Bind the exact opening sample, even if a new report arrived since sampling.
        if let Some(run) = failures.get(key) {
            let report_id = desqlo_server::evidence::identify(id, run);
            let received_at:Option<i64>=sqlx::query_scalar::<_,Option<i64>>("SELECT received FROM report_receipts WHERE device=? AND report_id=? AND received<=?")
                .bind(id).bind(&report_id).bind(now).fetch_optional(&mut *tx).await?.flatten();
            let e = desqlo_server::evidence::Evidence {
                run: run.clone(),
                report_id,
                received_at,
            };
            sqlx::query("INSERT INTO incident_sources VALUES(?,?,?,?)")
                .bind(id)
                .bind(alert)
                .bind(now)
                .bind(json!(e).to_string())
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query("INSERT INTO fleet_incidents(device_id,alert,opened) VALUES(?,?,?)")
            .bind(id)
            .bind(alert)
            .bind(now)
            .execute(&mut *tx)
            .await?;
    }
    for (id, alert) in previous.difference(active) {
        sqlx::query("UPDATE fleet_incidents SET cleared=max(opened,?) WHERE device_id=? AND alert=? AND cleared IS NULL")
            .bind(now).bind(id).bind(alert).execute(&mut *tx).await?;
    }
    sqlx::query("DELETE FROM fleet_incidents WHERE rowid IN (
        SELECT rowid FROM fleet_incidents WHERE cleared IS NOT NULL ORDER BY cleared DESC,rowid DESC LIMIT -1 OFFSET 1000)")
        .execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

// Logging has its own baseline so restarting a collector still announces active
// conditions without counting another opening in persistent history.
fn announce(previous: &Alerts, active: &Alerts, now: i64) {
    for (event, delta) in [
        ("fleet_opened", active.difference(previous)),
        ("fleet_cleared", previous.difference(active)),
    ] {
        for (id, alert) in delta {
            let Ok(alert) = serde_json::from_str::<serde_json::Value>(alert) else {
                continue;
            };
            eprintln!(
                "{}",
                json!({"at":now,"event":event,"device_id":id,"alert":alert})
            );
        }
    }
}

pub async fn run(state: AppState) {
    let log = std::env::var("DESQLO_FLEET_EVENTS").as_deref() == Ok("1");
    let mut failed = false;
    let mut risks = BTreeSet::new();
    let mut announced = Alerts::new();
    loop {
        tokio::time::sleep(Duration::from_secs(15)).await;
        if log {
            let now = unix_now_secs();
            match desqlo_server::tasks::supervision(&state.db, now).await {
                Ok(rows) => {
                    let current: BTreeSet<_> = rows.into_iter().collect();
                    for (event, changes) in [
                        ("task_risk_cleared", risks.difference(&current)),
                        ("task_risk_opened", current.difference(&risks)),
                    ] {
                        for (id, reason) in changes {
                            eprintln!(
                                "{}",
                                json!({"at":now,"event":event,"task_id":id,"reason":reason})
                            );
                        }
                    }
                    risks = current;
                }
                Err(_) => eprintln!("{}", json!({"at":now,"event":"task_monitor_unavailable"})),
            }
        }
        let result = sample(&state).await;
        if failed != result.is_err() {
            failed = result.is_err();
            eprintln!(
                "{}",
                json!({"event":if failed {"fleet_monitor_unavailable"}else{"fleet_monitor_restored"}})
            );
        }
        if let Ok((active, now)) = result {
            if log {
                announce(&announced, &active, now);
            }
            announced = active;
        }
    }
}

async fn sample(state: &AppState) -> Result<(Alerts, i64), desqlo_server::DbError> {
    let devices = state.db.list_devices().await?;
    let cleared_ids = desqlo_server::evidence::cleared_failures(&state.db).await?;
    let now = unix_now_secs();
    let mut active = Alerts::new();
    let mut failures = Failures::new();
    for d in devices {
        let runs = d
            .summary
            .as_deref()
            .and_then(parse_runs)
            .unwrap_or_default();
        let alerts = evaluate(
            state.online_devices.contains_key(&d.id),
            d.quarantined,
            d.last_seen_at,
            &runs,
            now,
        );
        for alert in desqlo_server::evidence::current_alerts(&d.id, &runs, &cleared_ids, alerts) {
            let key = (d.id.clone(), json!(alert).to_string());
            if let desqlo_proto::monitor::Alert::Failed(suite) = &alert {
                let mut selected = runs.iter().filter(|r| r.suite == *suite);
                if let Some(first) = selected.next()
                    && !selected
                        .any(|r| r.finished_at == first.finished_at && json!(r) != json!(first))
                {
                    failures.insert(key.clone(), first.clone());
                }
            }
            active.insert(key);
        }
    }
    record(&state.db, &active, now, &failures).await?;
    Ok((active, now))
}

#[tokio::test]
async fn repeated_samples_and_restart_preserve_one_open_incident() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("memory.db");
    let db = Database::open(&path).await.unwrap();
    sqlx::query("INSERT INTO devices(id,label,ed25519_pk_b64,fingerprint,created_at) VALUES('a','lab','test','fp',0)").execute(db.pool()).await.unwrap();
    let active = Alerts::from([("a".into(), json!({"failed":"unit"}).to_string())]);
    let mut run = TestRun {
        suite: "unit".into(),
        passed: 9,
        failed: 1,
        skipped: 0,
        revision: None,
        finished_at: 8,
    };
    desqlo_server::evidence::ingest(&db, "a", std::slice::from_ref(&run), 9)
        .await
        .unwrap();
    let key = active.first().unwrap().clone();
    let mut failures = Failures::from([(key.clone(), run.clone())]);
    record(&db, &active, 10, &failures).await.unwrap();
    db.pool().close().await;
    let db = Database::open(&path).await.unwrap();
    use desqlo_server::evidence::{cleared_failures, current_alerts, ingest};
    ingest(&db, "a", &[], 11).await.unwrap();
    record(&db, &Alerts::new(), 12, &failures).await.unwrap();
    ingest(&db, "a", std::slice::from_ref(&run), 13)
        .await
        .unwrap();
    let cleared = cleared_failures(&db).await.unwrap();
    let observed = |r: &TestRun| {
        current_alerts(
            "a",
            std::slice::from_ref(r),
            &cleared,
            evaluate(true, false, Some(14), std::slice::from_ref(r), 14),
        )
    };
    assert!(observed(&run).is_empty());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM fleet_incidents")
            .fetch_one(db.pool())
            .await
            .unwrap(),
        1
    );
    run.finished_at = 17;
    assert_eq!(observed(&run).len(), 1);
    desqlo_server::evidence::ingest(&db, "a", std::slice::from_ref(&run), 18)
        .await
        .unwrap();
    failures.insert(key, run);
    record(&db, &active, 20, &failures).await.unwrap();
    record(&db, &active, 40, &failures).await.unwrap();
    let rows = sqlx::query_as::<_, (i64, Option<i64>)>(
        "SELECT opened,cleared FROM fleet_incidents ORDER BY opened",
    )
    .fetch_all(db.pool())
    .await
    .unwrap();
    assert_eq!(rows, [(10, Some(12)), (20, None)]);
    let receipts: Vec<i64> = sqlx::query_scalar(
        "SELECT json_extract(failure,'$.received_at') FROM incident_sources ORDER BY opened",
    )
    .fetch_all(db.pool())
    .await
    .unwrap();
    assert_eq!(receipts, [9, 18]);
    sqlx::query(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<1001)
      INSERT INTO fleet_incidents SELECT 'a','1',i,i+1 FROM n",
    )
    .execute(db.pool())
    .await
    .unwrap();
    let mut more = active.clone();
    more.insert(("a".into(), json!("offline").to_string()));
    record(&db, &more, 1100, &failures).await.unwrap();
    let counts =
        sqlx::query_as::<_, (i64, i64)>("SELECT count(cleared),count(*) FROM fleet_incidents")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(counts, (1000, 1002));
}
