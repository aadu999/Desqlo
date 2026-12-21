//! Content identity describes an authenticated summary, not a unique test execution.
use crate::Database;
use desqlo_proto::monitor::{TestRun, parse_runs};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::SqliteConnection;

#[derive(Clone, Serialize, Deserialize)]
pub struct Evidence {
    pub report_id: String,
    pub received_at: Option<i64>,
    pub run: TestRun,
}

pub fn identify(device: &str, run: &TestRun) -> String {
    let key = json!([
        device,
        run.suite,
        run.finished_at,
        run.revision,
        run.passed,
        run.failed,
        run.skipped
    ]);
    base64::Engine::encode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        Sha256::digest(key.to_string().as_bytes()),
    )
}

// Store the first gateway observation, including initially future-dated summaries.
// Retire older receipts behind a conservative watermark: after eviction we no
// longer know their original receipt and cannot prove freshness by retransmission.
pub async fn ingest(
    db: &Database,
    device: &str,
    runs: &[TestRun],
    now: i64,
) -> Result<(), sqlx::Error> {
    let mut tx = db.pool().begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("UPDATE report_receipts SET current=0 WHERE device=? AND current=1")
        .bind(device)
        .execute(&mut *tx)
        .await?;
    for r in runs {
        sqlx::query(
            "INSERT INTO report_receipts(device,report_id,suite,finished,received,current)
        VALUES(?,?,?,?,CASE WHEN ? > coalesce((SELECT finished FROM receipt_floor WHERE device=?),0)
        THEN ? END,1) ON CONFLICT(device,report_id) DO UPDATE SET current=1",
        )
        .bind(device)
        .bind(identify(device, r))
        .bind(&r.suite)
        .bind(r.finished_at)
        .bind(r.finished_at)
        .bind(device)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    let cutoff:Option<i64>=sqlx::query_scalar("SELECT finished FROM report_receipts WHERE device=? AND current=0 ORDER BY finished DESC LIMIT 1 OFFSET 512")
        .bind(device).fetch_optional(&mut *tx).await?;
    if let Some(cutoff) = cutoff {
        sqlx::query("INSERT INTO receipt_floor VALUES(?,?) ON CONFLICT(device) DO UPDATE SET finished=max(finished,excluded.finished)")
            .bind(device).bind(cutoff).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM report_receipts WHERE device=? AND current=0 AND finished<=?")
            .bind(device)
            .bind(cutoff)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("INSERT INTO test_reports(device_id,summary) VALUES (?,?) ON CONFLICT(device_id) DO UPDATE SET summary=excluded.summary")
        .bind(device).bind(json!(runs).to_string()).execute(&mut *tx).await?;
    tx.commit().await
}

pub async fn latest(
    db: &mut SqliteConnection,
    device: &str,
    suite: &str,
) -> Result<Option<Evidence>, sqlx::Error> {
    let raw:Option<String>=sqlx::query_scalar("SELECT t.summary FROM devices d JOIN test_reports t ON t.device_id=d.id
        LEFT JOIN device_access a ON a.fingerprint=d.fingerprint WHERE d.id=? AND coalesce(a.quarantined,0)=0")
        .bind(device).fetch_optional(&mut *db).await?;
    let rows = raw.as_deref().and_then(parse_runs).unwrap_or_default();
    let mut matches = rows.into_iter().filter(|r| r.suite == suite);
    let Some(run) = matches.next() else {
        return Ok(None);
    };
    let report_id = identify(device, &run);
    if matches.any(|r| r.finished_at == run.finished_at && identify(device, &r) != report_id) {
        return Ok(None);
    }
    // A later snapshot may omit the conflicting or newer summary.
    let receipt:Option<(Option<i64>,)>=sqlx::query_as("SELECT received FROM report_receipts WHERE device=? AND report_id=? AND current=1
      AND NOT EXISTS(SELECT 1 FROM report_receipts WHERE device=? AND suite=? AND finished>=? AND report_id!=?)
      AND NOT EXISTS(SELECT 1 FROM receipt_floor WHERE device=? AND finished>=?)")
      .bind(device).bind(&report_id).bind(device).bind(suite).bind(run.finished_at).bind(&report_id)
      .bind(device).bind(run.finished_at).fetch_optional(db).await?;
    Ok(Some(Evidence {
        run,
        report_id,
        received_at: receipt.and_then(|r| r.0),
    }))
}
