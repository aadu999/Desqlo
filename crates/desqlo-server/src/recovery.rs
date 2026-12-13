//! Owner observations and corroborating test summaries, separate from alert clearance.
use crate::{AppState, AuthError, AuthenticatedSession, DbError, SteppedUpSession, unix_now_secs};
use axum::{Json, extract::State};
use desqlo_proto::monitor::{TestRun, parse_runs, valid_revision, valid_suite};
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
    let rows = sqlx::query(
        "SELECT r.*,d.label FROM recovery_cases r JOIN devices d ON d.id=r.device
        ORDER BY r.closed IS NULL DESC, r.created DESC,r.rowid DESC",
    )
    .fetch_all(s.db.pool())
    .await
    .map_err(DbError::from)?;
    let cases:Vec<_>=rows.into_iter().map(|r|json!({
        "id":r.get::<String,_>("id"),"device":r.get::<String,_>("device"),"label":r.get::<String,_>("label"),
        "suite":r.get::<String,_>("suite"),"opened":r.get::<i64,_>("opened"),"created":r.get::<i64,_>("created"),
        "note":r.get::<String,_>("note"),"expected":r.get::<String,_>("expected"),
        "baseline":r.get::<i64,_>("baseline"),"original":r.get::<Option<String>,_>("original"),
        "total":r.get::<i64,_>("total"),"failed":r.get::<i64,_>("failed"),
        "task":r.get::<Option<String>,_>("task"),"title":r.get::<Option<String>,_>("title"),
        "closed":r.get::<Option<i64>,_>("closed"),"passed_at":r.get::<Option<i64>,_>("passed_at")
    })).collect();
    Ok(Json(json!(cases)))
}

async fn latest(
    db: &mut SqliteConnection,
    device: &str,
    suite: &str,
    now: i64,
) -> Result<TestRun, AuthError> {
    let raw:Option<String>=sqlx::query_scalar("SELECT t.summary FROM devices d JOIN test_reports t ON t.device_id=d.id
        LEFT JOIN device_access a ON a.fingerprint=d.fingerprint WHERE d.id=? AND coalesce(a.quarantined,0)=0")
        .bind(device).fetch_optional(db).await.map_err(DbError::from)?;
    let rows = raw.as_deref().and_then(parse_runs).unwrap_or_default();
    let mut matches = rows.into_iter().filter(|r| r.suite == suite);
    let first = matches
        .next()
        .ok_or_else(|| conflict("No report available from this device and suite."))?;
    if first.finished_at > now
        || first.finished_at < now - 86400
        || matches
            .next()
            .is_some_and(|r| r.finished_at == first.finished_at)
    {
        return Err(conflict(
            "Need one unambiguous latest result from the past 24 hours.",
        ));
    }
    Ok(first)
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
            let run = latest(&mut tx, &device, &suite, now).await?;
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
                AND (SELECT count(*) FROM recovery_cases WHERE closed IS NULL)<100")
                .bind(&id).bind(&device).bind(&suite).bind(opened).bind(now).bind(run.finished_at).bind(run.revision)
                .bind(i64::from(run.passed+run.failed+run.skipped)).bind(i64::from(run.failed)).bind(expected).bind(note.trim())
                .bind(&task).bind(&task).bind(&device).bind(json!({"failed":suite}).to_string()).bind(opened)
                .bind(&task).bind(&task).execute(&mut *tx).await.map_err(DbError::from)?;
            if result.rows_affected() != 1 {
                return Err(conflict(
                    "Check the open incident, existing pending checks, task and 100-check limit.",
                ));
            }
            id
        }
        Change::Check { id } => {
            let row = sqlx::query("SELECT * FROM recovery_cases WHERE id=? AND closed IS NULL")
                .bind(&id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(DbError::from)?
                .ok_or_else(|| conflict("Check is no longer pending."))?;
            let run = latest(&mut tx, row.get("device"), row.get("suite"), now).await?;
            if run.finished_at <= row.get::<i64, _>("created")
                || run.revision.as_deref() != Some(row.get::<&str, _>("expected"))
                || run.skipped != 0
                || run.failed != 0
                || i64::from(run.passed) != row.get::<i64, _>("total")
            {
                return Err(conflict(
                    "Waiting for a newer all-pass run on the expected commit with the original test count.",
                ));
            }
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
