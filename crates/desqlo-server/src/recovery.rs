//! Owner observations and corroborating test summaries, separate from alert clearance.
use crate::{AppState, AuthError, AuthenticatedSession, DbError, SteppedUpSession, unix_now_secs};
use axum::{Json, extract::State};
use desqlo_proto::monitor::{TestRun, valid_revision, valid_suite};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{Row, SqliteConnection};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Change {
    Record {
        device: String,
        suite: String,
        opened: i64,
        baseline: TestRun,
        expected: String,
        note: String,
        task: Option<String>,
    },
    Check {
        id: String,
    },
    Dismiss {
        id: String,
    },
}

fn conflict(message: &str) -> AuthError {
    AuthError::Conflict(message.into())
}

pub(crate) async fn list(
    State(s): State<AppState>,
    _: AuthenticatedSession,
) -> Result<Json<Value>, AuthError> {
    let mut tx = s.db.pool().begin().await.map_err(DbError::from)?;
    let now = unix_now_secs();
    let rows = sqlx::query(
        "SELECT r.*,d.label,e.source,e.rerun FROM recovery_cases r JOIN devices d ON d.id=r.device LEFT JOIN recovery_evidence e ON e.id=r.id
        ORDER BY r.closed IS NULL DESC, r.created DESC,r.rowid DESC",
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(DbError::from)?;
    let mut cases = Vec::new();
    for r in rows {
        let rerun = frozen(&r, "rerun");
        let (outcome, reason) = if r.get::<Option<i64>, _>("passed_at").is_some() {
            if rerun.is_some() {
                (
                    "matched",
                    "Matched passing report. Test selection and root cause remain unknown.",
                )
            } else {
                ("inconclusive", "Legacy pass has no frozen rerun evidence.")
            }
        } else if r.get::<Option<i64>, _>("closed").is_some() {
            ("dismissed", "Closed without verification.")
        } else {
            evaluate(&mut tx, &r, now).await?.err().unwrap_or((
                "inconclusive",
                "Candidate available. Check latest run to confirm.",
            ))
        };
        cases.push(json!({
        "outcome":outcome,"reason":reason,"source":frozen(&r,"source"),"rerun":rerun,
        "id":r.get::<String,_>("id"),"device":r.get::<String,_>("device"),"label":r.get::<String,_>("label"),
        "suite":r.get::<String,_>("suite"),"opened":r.get::<i64,_>("opened"),"created":r.get::<i64,_>("created"),
        "note":r.get::<String,_>("note"),"expected":r.get::<String,_>("expected"),
        "baseline":r.get::<i64,_>("baseline"),"original":r.get::<Option<String>,_>("original"),
        "total":r.get::<i64,_>("total"),"failed":r.get::<i64,_>("failed"),
        "task":r.get::<Option<String>,_>("task"),"title":r.get::<Option<String>,_>("title"),
        "closed":r.get::<Option<i64>,_>("closed"),"passed_at":r.get::<Option<i64>,_>("passed_at")
    }));
    }
    tx.commit().await.map_err(DbError::from)?;
    Ok(Json(json!(cases)))
}

use crate::evidence::{Evidence, latest};
use sqlx::sqlite::SqliteRow;

fn frozen(row: &SqliteRow, column: &str) -> Option<Evidence> {
    row.get::<Option<String>, _>(column)
        .and_then(|v| serde_json::from_str(&v).ok())
}
type Verdict = Result<Evidence, (&'static str, &'static str)>;
fn decide(
    source: Option<&Evidence>,
    candidate: Option<Evidence>,
    created: i64,
    expected: &str,
    total: i64,
    now: i64,
) -> Verdict {
    let unknown = "inconclusive";
    let Some(source) = source else {
        return Err((
            unknown,
            "Legacy record lacks frozen evidence. Record a new action.",
        ));
    };
    let Some(e) = candidate else {
        return Err((
            unknown,
            "No unambiguous report for this device and suite. Check availability, identity and timestamps.",
        ));
    };
    let Some(received) = e.received_at else {
        return Err((
            unknown,
            "Receipt missing, conflicting or superseded report.",
        ));
    };
    let r = &e.run;
    if r.finished_at <= created || received <= created || e.report_id == source.report_id {
        return Err((
            unknown,
            "Awaiting a new report finished and received after the action.",
        ));
    }
    if r.finished_at < now - 86400 || r.finished_at > received || received > now {
        return Err((
            unknown,
            "Report is stale or future-dated. Check both clocks.",
        ));
    }
    let Some(revision) = r.revision.as_deref() else {
        return Err((unknown, "Missing tested revision."));
    };
    if revision != expected {
        return Err((
            "mismatch",
            "Tested revision differs from the expected commit.",
        ));
    }
    if r.failed != 0 || r.skipped != 0 || i64::from(r.passed) != total {
        return Err((
            "mismatch",
            "Expected all tests passing, no skips and the original test count.",
        ));
    }
    Ok(e)
}

async fn evaluate(
    db: &mut SqliteConnection,
    r: &SqliteRow,
    now: i64,
) -> Result<Verdict, AuthError> {
    let e = latest(db, r.get("device"), r.get("suite"))
        .await
        .map_err(DbError::from)?;
    Ok(decide(
        frozen(r, "source").as_ref(),
        e,
        r.get("created"),
        r.get("expected"),
        r.get("total"),
        now,
    ))
}

pub(crate) async fn change(
    State(s): State<AppState>,
    _: SteppedUpSession,
    Json(change): Json<Change>,
) -> Result<Json<Value>, AuthError> {
    let mut tx =
        s.db.pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(DbError::from)?;
    let now = unix_now_secs();
    let id = match change {
        Change::Record {
            device,
            suite,
            opened,
            baseline,
            expected,
            note,
            task,
        } => {
            if !valid_suite(&suite)
                || !valid_revision(&expected)
                || note.trim().is_empty()
                || note.len() > 1200
                || note.chars().any(|c| c.is_control() && c != '\n')
            {
                return Err(AuthError::BadRequest(
                    "Enter a full lowercase commit and an action within 1200 bytes.".into(),
                ));
            }
            let source=latest(&mut tx,&device,&suite).await.map_err(DbError::from)?
            .filter(|e|e.run.finished_at>=now-86400 && e.received_at.is_some_and(|t|e.run.finished_at<=t && t<=now))
            .ok_or_else(||conflict("Need one current failing report with an unambiguous receipt in the past 24 hours."))?;
            let run = &source.run;
            if run.failed == 0 || json!(run) != json!(baseline) {
                return Err(conflict(
                    "The failing run changed. Refresh and review it again.",
                ));
            }
            let id = Uuid::new_v4().to_string();
            let result=sqlx::query("INSERT OR IGNORE INTO recovery_cases
                (id,device,suite,opened,created,baseline,original,total,failed,expected,note,task,title)
                SELECT ?,?,?,?,?,?,?,?,?,?,?,?,(SELECT title FROM work_items WHERE id=?)
                WHERE EXISTS(SELECT 1 FROM fleet_incidents WHERE device_id=? AND alert=? AND opened=? AND cleared IS NULL)
                AND (? IS NULL OR EXISTS(SELECT 1 FROM work_items WHERE id=? AND status IN ('completed','failed')))
                AND NOT EXISTS(SELECT 1 FROM recovery_cases WHERE device=? AND suite=? AND opened=?
                    AND baseline=? AND expected=? AND note=? AND task IS ?)
                AND (SELECT count(*) FROM recovery_cases WHERE closed IS NULL)<100")
                .bind(&id).bind(&device).bind(&suite).bind(opened).bind(now).bind(run.finished_at).bind(&run.revision)
                .bind(i64::from(run.passed+run.failed+run.skipped)).bind(i64::from(run.failed)).bind(&expected).bind(note.trim())
                .bind(&task).bind(&task).bind(&device).bind(json!({"failed":suite}).to_string()).bind(opened)
                .bind(&task).bind(&task).bind(&device).bind(&suite).bind(opened).bind(run.finished_at)
                .bind(&expected).bind(note.trim()).bind(&task).execute(&mut *tx).await.map_err(DbError::from)?;
            if result.rows_affected() != 1 {
                return Err(conflict(
                    "Check the open incident, existing pending checks, task and 100-check limit.",
                ));
            }
            sqlx::query("INSERT INTO recovery_evidence(id,source) VALUES(?,?)")
                .bind(&id)
                .bind(json!(source).to_string())
                .execute(&mut *tx)
                .await
                .map_err(DbError::from)?;
            id
        }
        Change::Check { id } => {
            let row = sqlx::query("SELECT r.*,e.source FROM recovery_cases r LEFT JOIN recovery_evidence e ON e.id=r.id WHERE r.id=? AND r.closed IS NULL")
                .bind(&id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(DbError::from)?
                .ok_or_else(|| conflict("Check is no longer pending."))?;
            let evidence = evaluate(&mut tx, &row, now)
                .await?
                .map_err(|(_, message)| conflict(message))?;
            sqlx::query("UPDATE recovery_evidence SET rerun=? WHERE id=?")
                .bind(json!(evidence).to_string())
                .bind(&id)
                .execute(&mut *tx)
                .await
                .map_err(DbError::from)?;
            let run = evidence.run;
            sqlx::query("UPDATE recovery_cases SET closed=?,passed_at=? WHERE id=?")
                .bind(now)
                .bind(run.finished_at)
                .bind(&id)
                .execute(&mut *tx)
                .await
                .map_err(DbError::from)?;
            id
        }
        Change::Dismiss { id } => {
            if sqlx::query("UPDATE recovery_cases SET closed=? WHERE id=? AND closed IS NULL")
                .bind(now)
                .bind(&id)
                .execute(&mut *tx)
                .await
                .map_err(DbError::from)?
                .rows_affected()
                != 1
            {
                return Err(conflict("Check is no longer pending."));
            }
            id
        }
    };
    sqlx::query("DELETE FROM recovery_cases WHERE rowid IN (SELECT rowid FROM recovery_cases WHERE closed IS NOT NULL ORDER BY closed DESC,rowid DESC LIMIT -1 OFFSET 200)")
        .execute(&mut *tx).await.map_err(DbError::from)?;
    tx.commit().await.map_err(DbError::from)?;
    Ok(Json(json!({"id":id})))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Database, evidence::ingest};

    #[tokio::test]
    async fn incident_contract_and_restart() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../../tests/fixtures/incident.json")).unwrap();
        let now = fixture["now"].as_i64().unwrap();
        let created = fixture["created"].as_i64().unwrap();
        let expected = fixture["expected"].as_str().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        for case in fixture["cases"].as_array().unwrap() {
            let path = tmp.path().join(case["name"].as_str().unwrap());
            let db = Database::open(&path).await.unwrap();
            for name in ["pi-a", "pi-b"] {
                sqlx::query("INSERT INTO devices(id,label,ed25519_pk_b64,fingerprint,created_at) VALUES(?,?,?,?,0)")
                .bind(name).bind(name).bind(name).bind(name).execute(db.pool()).await.unwrap();
            }
            let failure: TestRun =
                serde_json::from_value(fixture["baseline"]["run"].clone()).unwrap();
            ingest(
                &db,
                "pi-a",
                &[failure],
                fixture["baseline"]["received_at"].as_i64().unwrap(),
            )
            .await
            .unwrap();
            let source = latest(&mut *db.pool().acquire().await.unwrap(), "pi-a", "E")
                .await
                .unwrap()
                .unwrap();
            for report in case["reports"].as_array().unwrap() {
                let run: TestRun = serde_json::from_value(report["run"].clone()).unwrap();
                let device = report["device"].as_str().unwrap();
                let receipt = report["received_at"].as_i64().unwrap();
                ingest(&db, device, std::slice::from_ref(&run), receipt)
                    .await
                    .unwrap();
                ingest(&db, device, &[run], now).await.unwrap();
            }
            if case["name"] == "evicted" {
                ingest(&db, "pi-a", &[], now).await.unwrap();
            }
            db.pool().close().await;
            let db = Database::open(&path).await.unwrap();
            let evidence = latest(&mut *db.pool().acquire().await.unwrap(), "pi-a", "E")
                .await
                .unwrap();
            let result = decide(Some(&source), evidence, created, expected, 10, now);
            let outcome = match result {
                Ok(e) => {
                    assert_ne!(source.report_id, e.report_id);
                    assert_eq!(e.received_at, Some(now - 18));
                    // A once-eligible report expires. A newer failure cannot be
                    // hidden by replaying the older passing snapshot alone.
                    assert!(
                        decide(
                            Some(&source),
                            Some(e.clone()),
                            created,
                            expected,
                            10,
                            now + 86401
                        )
                        .is_err()
                    );
                    let mut newer = source.run.clone();
                    newer.finished_at = now;
                    ingest(&db, "pi-a", &[newer], now).await.unwrap();
                    ingest(&db, "pi-a", &[e.run], now + 1).await.unwrap();
                    let replay = latest(&mut *db.pool().acquire().await.unwrap(), "pi-a", "E")
                        .await
                        .unwrap();
                    assert!(decide(Some(&source), replay, created, expected, 10, now + 1).is_err());
                    "matched"
                }
                Err((outcome, _)) => outcome,
            };
            assert_eq!(case["outcome"], outcome, "{}", case["name"]);
        }
    }
}
