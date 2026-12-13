//! Durable incident transitions. Machine-readable logging remains opt-in.
use desqlo_proto::monitor::{evaluate, parse_runs};
use desqlo_server::{AppState, Database, unix_now_secs};
use serde_json::json;
use std::collections::BTreeSet;
use std::time::Duration;

type Alerts = BTreeSet<(String, String)>;

async fn record(db: &Database, active: &Alerts, now: i64) -> Result<(), sqlx::Error> {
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
    let mut tx = db.pool().begin().await?;
    for (id, alert) in active.difference(&previous) {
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
    let now = unix_now_secs();
    let mut active = Alerts::new();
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
            active.insert((d.id.clone(), json!(alert).to_string()));
        }
    }
    record(&state.db, &active, now).await?;
    Ok((active, now))
}

#[tokio::test]
async fn repeated_samples_and_restart_preserve_one_open_incident() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("memory.db");
    let db = Database::open(&path).await.unwrap();
    sqlx::query("INSERT INTO devices(id,label,ed25519_pk_b64,fingerprint,created_at) VALUES('a','lab','test','fp',0)").execute(db.pool()).await.unwrap();
    let active = Alerts::from([("a".into(), json!({"failed":"unit"}).to_string())]);
    record(&db, &active, 10).await.unwrap();
    db.pool().close().await;
    let db = Database::open(&path).await.unwrap();
    record(&db, &active, 20).await.unwrap();
    record(&db, &Alerts::new(), 30).await.unwrap();
    record(&db, &active, 40).await.unwrap();
    let rows = sqlx::query_as::<_, (i64, Option<i64>)>(
        "SELECT opened,cleared FROM fleet_incidents ORDER BY opened",
    )
    .fetch_all(db.pool())
    .await
    .unwrap();
    assert_eq!(rows, [(10, Some(30)), (40, None)]);
    sqlx::query(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<1001)
      INSERT INTO fleet_incidents SELECT 'a','1',i,i+1 FROM n",
    )
    .execute(db.pool())
    .await
    .unwrap();
    let mut more = active.clone();
    more.insert(("a".into(), json!("offline").to_string()));
    record(&db, &more, 1100).await.unwrap();
    let counts =
        sqlx::query_as::<_, (i64, i64)>("SELECT count(cleared),count(*) FROM fleet_incidents")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(counts, (1000, 1002));
}
