//! Operator-approved incident snapshots remain local. Only aliases travel to delegates.
use super::*;
use crate::evidence::{Evidence, identify, latest};
use sqlx::SqliteConnection;
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Key {
    device: String,
    suite: String,
    opened: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    id: String,
    device: String,
    suite: String,
    opened: i64,
    packet: Value,
    snapshot: Value,
    analysts: Vec<String>,
    reviewer: String,
    max_claims: usize,
}

fn unavailable() -> AuthError {
    AuthError::Conflict(
        "Incident evidence changed or unavailable. Refresh and preview again.".into(),
    )
}

fn alias(labels: &mut Vec<String>, name: &str, prefix: &str) -> String {
    let pos = labels.iter().position(|v| v == name).unwrap_or_else(|| {
        labels.push(name.to_owned());
        labels.len() - 1
    });
    format!("{prefix}{}", pos + 1)
}

async fn freeze(db: &mut SqliteConnection, key: &Key, now: i64) -> Result<Value, AuthError> {
    let raw: String = sqlx::query_scalar(
        "SELECT s.failure FROM incident_sources s JOIN fleet_incidents i
 ON (i.device_id,i.alert,i.opened)=(s.device,s.alert,s.opened)
 WHERE s.device=? AND s.alert=? AND s.opened=? AND i.cleared IS NULL",
    )
    .bind(&key.device)
    .bind(json!({"failed":key.suite}).to_string())
    .bind(key.opened)
    .fetch_optional(&mut *db)
    .await
    .map_err(DbError::from)?
    .ok_or_else(unavailable)?;
    let opening: Evidence = serde_json::from_str(&raw).map_err(|_| unavailable())?;
    let current = latest(db, &key.device, &key.suite)
        .await
        .map_err(DbError::from)?
        .ok_or_else(unavailable)?;
    let eligible = |e: &Evidence| {
        e.run.revision.is_some()
            && e.run.finished_at >= now - 86400
            && e.received_at
                .is_some_and(|t| e.run.finished_at <= t && t <= now)
    };
    if !eligible(&opening)
        || !eligible(&current)
        || current.run.failed == 0
        || opening.run.failed == 0
        || opening.run.suite != key.suite
        || opening.report_id != identify(&key.device, &opening.run)
    {
        return Err(unavailable());
    }
    // R1 may have left the latest snapshot. Its original receipt must still
    // be retained and unambiguous, even after a newer failure arrived.
    sqlx::query(
        "SELECT 1 FROM report_receipts r
         WHERE r.device=? AND r.suite=? AND r.report_id=? AND r.finished=? AND r.received=?
         AND NOT EXISTS (SELECT 1 FROM report_receipts c WHERE c.device=r.device
             AND c.suite=r.suite AND c.finished=r.finished AND c.report_id!=r.report_id)
         AND NOT EXISTS (SELECT 1 FROM receipt_floor f WHERE f.device=r.device
             AND f.finished>=r.finished)",
    )
    .bind(&key.device)
    .bind(&key.suite)
    .bind(&opening.report_id)
    .bind(opening.run.finished_at)
    .bind(opening.received_at)
    .fetch_optional(&mut *db)
    .await
    .map_err(DbError::from)?
    .ok_or_else(unavailable)?;
    let mut reports = vec![(key.device.clone(), opening)];
    if current.report_id != reports[0].1.report_id {
        reports.push((key.device.clone(), current));
    }
    // Order the newest peer ahead of local history, then by finish time and stable identity.
    let rows=sqlx::query_as::<_,(String,String,i64,String)>("WITH candidates AS (
 SELECT DISTINCT r.device,r.report_id,r.received,j.value AS run,r.finished,
 row_number() OVER(PARTITION BY r.device=? ORDER BY r.finished DESC,r.device,r.report_id) AS n
 FROM report_receipts r JOIN test_reports t ON t.device_id=r.device
 JOIN devices d ON d.id=r.device LEFT JOIN device_access a ON a.fingerprint=d.fingerprint
 JOIN json_each(t.summary) j ON json_extract(j.value,'$.suite')=r.suite AND json_extract(j.value,'$.finished_at')=r.finished
 WHERE r.current=1 AND r.suite=? AND r.finished>=? AND r.received BETWEEN r.finished AND ?
 AND coalesce(a.quarantined,0)=0 AND json_extract(j.value,'$.revision') IS NOT NULL
 AND NOT EXISTS(SELECT 1 FROM report_receipts c WHERE c.device=r.device AND c.suite=r.suite AND c.finished=r.finished AND c.report_id!=r.report_id)
 AND NOT EXISTS(SELECT 1 FROM receipt_floor f WHERE f.device=r.device AND f.finished>=r.finished))
 SELECT device,report_id,received,run FROM candidates
 ORDER BY (device!=? AND n=1) DESC,finished DESC,device,report_id LIMIT 120")
 .bind(&key.device).bind(&key.suite).bind(now-86400).bind(now).bind(&key.device)
 .fetch_all(&mut *db).await.map_err(DbError::from)?;
    for (device, report_id, received, run) in rows {
        if reports.iter().any(|(_, e)| e.report_id == report_id) {
            continue;
        }
        let run = serde_json::from_str(&run).map_err(|_| unavailable())?;
        if identify(&device, &run) != report_id {
            continue;
        }
        reports.push((
            device,
            Evidence {
                report_id,
                received_at: Some(received),
                run,
            },
        ));
        if reports.len() == 6 {
            break;
        }
    }
    let newest = reports
        .iter()
        .map(|(_, e)| e.run.finished_at)
        .max()
        .ok_or_else(unavailable)?;
    let (mut hosts, mut builds, mut local, mut packet) = (vec![], vec![], vec![], vec![]);
    for (index, (device, e)) in reports.iter().enumerate() {
        let reference = format!("R{}", index + 1);
        let run = &e.run;
        let host = alias(&mut hosts, device, "H");
        let build = alias(
            &mut builds,
            run.revision.as_deref().ok_or_else(unavailable)?,
            "B",
        );
        let received = e.received_at.ok_or_else(unavailable)?;
        local.push(json!({"ref":reference,"device":device,"report_id":e.report_id,"run":run,"received_at":received}));
        packet.push(json!({"ref":reference,"host":host,"build":build,"age_seconds":newest-run.finished_at,"delay_seconds":received-run.finished_at,"passed":run.passed,"failed":run.failed,"skipped":run.skipped}));
    }
    Ok(
        json!({"snapshot":{"device":key.device,"suite":key.suite,"opened":key.opened,"reports":local},"packet":{"version":1,"reports":packet}}),
    )
}

pub(super) async fn preview(
    State(s): State<AppState>,
    _: AuthenticatedSession,
    Json(key): Json<Key>,
) -> Result<Json<Value>, AuthError> {
    let mut tx = s.db.pool().begin().await.map_err(DbError::from)?;
    let data = freeze(&mut tx, &key, unix_now_secs()).await?;
    tx.commit().await.map_err(DbError::from)?;
    Ok(Json(data))
}

pub(super) fn owner_task(row: SqliteRow) -> Value {
    let raw = row.get::<Option<String>, _>("local_evidence");
    let mut t = task(row);
    if let Some(raw) = raw {
        t["evidence"] = serde_json::from_str(&raw).unwrap_or(Value::Null);
    }
    t
}

// Both launch paths reserve inside their writer transaction, so failed
// submissions roll back. An eligible report cannot finish after submission.
// Keep the exact 24-hour boundary, just like the freshness check in freeze.
pub(super) async fn reserve(
    db: &mut SqliteConnection,
    id: &str,
    now: i64,
) -> Result<(), AuthError> {
    sqlx::query("DELETE FROM mission_receipts WHERE expires < ?")
        .bind(now)
        .execute(&mut *db)
        .await
        .map_err(DbError::from)?;
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO mission_receipts(mission,expires)
         SELECT ?,? WHERE NOT EXISTS(SELECT 1 FROM mission_steps WHERE mission=?)",
    )
    .bind(id)
    .bind(now + 86400)
    .bind(id)
    .execute(db)
    .await
    .map_err(DbError::from)?;
    if inserted.rows_affected() != 1 {
        return Err(AuthError::Conflict(
            "Mission already submitted. Check the task board.".into(),
        ));
    }
    Ok(())
}

pub(super) async fn launch(
    State(s): State<AppState>,
    _: SteppedUpSession,
    Json(plan): Json<Request>,
) -> Result<Json<Value>, AuthError> {
    let policy = s.routing.as_deref().ok_or_else(|| {
        AuthError::Conflict("Configure worker routing and an estimated budget first.".into())
    })?;
    let id = Uuid::parse_str(&plan.id)
        .map_err(|_| AuthError::BadRequest("Invalid mission ID".into()))?
        .to_string();
    let count = plan.analysts.len();
    if !(1..=2).contains(&count)
        || plan.max_claims != count + 1
        || plan
            .analysts
            .iter()
            .chain([&plan.reviewer])
            .collect::<HashSet<_>>()
            .len()
            != count + 1
    {
        return Err(AuthError::BadRequest(
            "Choose one or two distinct analysts and a separate reviewer.".into(),
        ));
    }
    let mut tx =
        s.db.pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(DbError::from)?;
    let now = unix_now_secs();
    reserve(&mut tx, &id, now).await?;
    let key = Key {
        device: plan.device,
        suite: plan.suite,
        opened: plan.opened,
    };
    if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM incident_jobs e JOIN work_items w ON w.id=e.task_id WHERE device=? AND suite=? AND opened=? AND status IN ('waiting','running'))")
 .bind(&key.device).bind(&key.suite).bind(key.opened).fetch_one(&mut *tx).await.map_err(DbError::from)?{
 return Err(AuthError::Conflict("This incident already has an unfinished mission.".into()))
 }
    let frozen = freeze(&mut tx, &key, now).await?;
    if frozen["snapshot"] != plan.snapshot || frozen["packet"] != plan.packet {
        return Err(unavailable());
    }
    let mut budget = policy.daily_cents
        - sqlx::query_scalar::<_, i64>("SELECT cents FROM model_spend WHERE day=?")
            .bind(now / 86400)
            .fetch_optional(&mut *tx)
            .await
            .map_err(DbError::from)?
            .unwrap_or_default();
    let mut parents = Vec::new();
    for (index, name) in plan.analysts.iter().chain([&plan.reviewer]).enumerate() {
        let review = index == count;
        let (step, kind) = if review {
            ("Review", "reviewer")
        } else if index == 0 {
            ("Revision", "revision")
        } else {
            ("Host", "host")
        };
        let role = if review { "review" } else { "analysis" };
        let offline = || {
            AuthError::Conflict(
                "Choose recently polled workers allowed by the current policy.".into(),
            )
        };
        let route = policy
            .workers
            .iter()
            .find(|r| r.name == *name && r.role == role)
            .ok_or_else(offline)?;
        if !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM model_polls WHERE name=? AND seen>? AND seen<=?)",
        )
        .bind(name)
        .bind(now - 45)
        .bind(now)
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from)?
        {
            return Err(offline());
        }
        budget -= route.cents;
        if budget < 0 {
            return Err(AuthError::Conflict(
                "Insufficient estimated daily worker budget.".into(),
            ));
        }
        let task = NewTask {
            title: format!("Incident · {step}"),
            instructions: json!({"kind":"incident_v1","role":kind,"packet":plan.packet})
                .to_string(),
            role: Some(role.into()),
            assignee: Some(name.clone()),
            image: None,
            not_before: None,
            depends_on: if review { parents.clone() } else { vec![] },
        };
        let created = insert_task(&mut tx, task, now, Some(policy)).await?;
        let task_id = created["id"].as_str().ok_or_else(changed)?;
        sqlx::query("INSERT INTO mission_steps(mission,step,task_id) VALUES(?,?,?)")
            .bind(&id)
            .bind(step)
            .bind(task_id)
            .execute(&mut *tx)
            .await
            .map_err(DbError::from)?;
        sqlx::query("INSERT INTO incident_jobs VALUES(?,?,?,?,?)")
            .bind(task_id)
            .bind(&key.device)
            .bind(&key.suite)
            .bind(key.opened)
            .bind(frozen.to_string())
            .execute(&mut *tx)
            .await
            .map_err(DbError::from)?;
        parents.push(task_id.to_owned());
    }
    prune(&mut tx).await?;
    tx.commit().await.map_err(DbError::from)?;
    Ok(Json(json!({"mission":id,"tasks":parents})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Finding {
    hypothesis: String,
    missing_evidence: String,
    next_check: String,
    expected_outcomes: String,
    evidence_refs: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Verdict {
    verdict: String,
    reason: String,
    next_check: String,
    evidence_refs: Vec<String>,
}

fn validate(text: &str, review: bool, success: bool, n: i64) -> bool {
    let field =
        |s: &str| !s.trim().is_empty() && s.len() <= 480 && !s.chars().any(char::is_control);
    let refs = |v: &[String]| {
        (1..=6).contains(&v.len())
            && v.iter().any(|r| r == "R1")
            && v.iter().collect::<HashSet<_>>().len() == v.len()
            && v.iter().all(|r| (1..=n).any(|i| *r == format!("R{i}")))
    };
    if text.len() > 4000 {
        return false;
    }
    if review {
        serde_json::from_str::<Verdict>(text).is_ok_and(|r| {
            matches!(
                (success, r.verdict.as_str()),
                (true, "supported") | (false, "reject" | "insufficient")
            ) && refs(&r.evidence_refs)
                && field(&r.reason)
                && field(&r.next_check)
        })
    } else {
        success
            && serde_json::from_str::<Finding>(text).is_ok_and(|r| {
                refs(&r.evidence_refs)
                    && field(&r.hypothesis)
                    && field(&r.next_check)
                    && field(&r.missing_evidence)
                    && field(&r.expected_outcomes)
            })
    }
}

// Use stored mission membership, never a title or instructions supplied by the caller.
pub(super) async fn result(
    db: &mut SqliteConnection,
    id: &str,
    status: &str,
    text: String,
    secret: &[u8],
    now: i64,
) -> Result<String, AuthError> {
    let info=sqlx::query_as::<_,(String,i64)>("SELECT role,json_array_length(evidence,'$.packet.reports') FROM incident_jobs JOIN model_jobs USING(task_id)
 JOIN work_items ON id=task_id JOIN delegates ON name=assignee WHERE task_id=? AND secret_hash=? AND expires>? AND status='running'")
 .bind(id).bind(secret).bind(now).fetch_optional(db).await.map_err(DbError::from)?;
    let Some((role, n)) = info else {
        return Ok(text);
    };
    if status == "running" {
        return Ok("Preparing evidence.".into());
    }
    if validate(&text, role == "review", status == "completed", n) {
        return Ok(text);
    }
    if status == "failed" {
        return Ok("Evidence worker failed.".into());
    }
    Err(AuthError::BadRequest(
        "Invalid evidence findings or references.".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ServerConfig, routing::Policy};
    #[test]
    fn only_bounded_supported_briefs_can_complete() {
        let mut verdict = json!({"verdict":"supported","reason":"test","next_check":"compare","evidence_refs":["R1","R2"]});
        assert!(validate(&verdict.to_string(), true, true, 2));
        assert!(!validate(&verdict.to_string(), true, true, 1));
        for refs in [
            json!([]),
            json!(["R2"]),
            json!(["R1", "R1"]),
            json!(["R1", "R3"]),
        ] {
            verdict["evidence_refs"] = refs;
            assert!(!validate(&verdict.to_string(), true, true, 2));
        }
        verdict["evidence_refs"] = json!(["R1"]);
        verdict["verdict"] = json!("insufficient");
        assert!(!validate(&verdict.to_string(), true, true, 2));
        assert!(validate(&verdict.to_string(), true, false, 2));
        verdict["reason"] = json!("x".repeat(481));
        assert!(!validate(&verdict.to_string(), true, false, 2));
    }
    #[tokio::test]
    async fn preview_and_launch_bind_reports_recipients_and_results() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("incident.db");
        let db = Database::open(&path).await.unwrap();
        let mut state = AppState::new(
            db.clone(),
            ServerConfig {
                db_path: path,
                listen_addr: "127.0.0.1:0".parse().unwrap(),
                rp_origin: "http://localhost:8090".into(),
                rp_id: "localhost".into(),
                require_stepup: true,
            },
        )
        .unwrap();
        let policy:Policy=serde_json::from_value(json!({"daily_cents":20,"workers":[{"name":"alpha","role":"analysis","cents":10},{"name":"judge","role":"review","cents":10}]})).unwrap();
        state.routing = Some(policy.into());
        let owner = || AuthenticatedSession {
            session_id: "s".into(),
            user_id: "u".into(),
            username: "owner".into(),
            stepup_verified_at: Some(unix_now_secs()),
        };
        let now = unix_now_secs();
        let key = || Key {
            device: "private-A".into(),
            suite: "secret-suite".into(),
            opened: now,
        };
        for (device, failed) in [("private-A", 1), ("private-B", 0)] {
            sqlx::query("INSERT INTO devices(id,label,ed25519_pk_b64,fingerprint,created_at) VALUES(?,?,?,?,0)").bind(device).bind(device).bind(device).bind(device).execute(db.pool()).await.unwrap();
            let run = desqlo_proto::monitor::TestRun {
                suite: key().suite,
                finished_at: now - 5,
                revision: Some("a".repeat(40)),
                passed: 10 - failed,
                failed,
                skipped: 0,
            };
            crate::evidence::ingest(&db, device, &[run], now)
                .await
                .unwrap();
        }
        let alert = json!({"failed":key().suite}).to_string();
        let e = latest(
            &mut db.pool().acquire().await.unwrap(),
            &key().device,
            &key().suite,
        )
        .await
        .unwrap()
        .unwrap();
        sqlx::query("INSERT INTO incident_sources VALUES('private-A',?,?,?)")
            .bind(&alert)
            .bind(now)
            .bind(json!(e).to_string())
            .execute(db.pool())
            .await
            .unwrap();
        sqlx::query("INSERT INTO fleet_incidents VALUES('private-A',?,?,NULL)")
            .bind(&alert)
            .bind(now)
            .execute(db.pool())
            .await
            .unwrap();
        // A legitimate historical opening remains eligible.
        let mut newer = e.run.clone();
        newer.finished_at += 1;
        crate::evidence::ingest(&db, &key().device, std::slice::from_ref(&newer), now)
            .await
            .unwrap();
        let data = preview(State(state.clone()), owner(), Json(key()))
            .await
            .unwrap()
            .0;
        assert_eq!(data["packet"]["reports"][2]["host"], "H2");
        assert_eq!(data["packet"]["reports"][2]["build"], "B1");
        let plan = || Request {
            id: Uuid::new_v4().to_string(),
            device: key().device,
            suite: key().suite,
            opened: now,
            packet: data["packet"].clone(),
            snapshot: data["snapshot"].clone(),
            analysts: vec!["alpha".into()],
            reviewer: "judge".into(),
            max_claims: 2,
        };
        let start = |p| launch(State(state.clone()), SteppedUpSession(owner()), Json(p));
        let token = issue_role(&db, "alpha", Some("analysis")).await.unwrap();
        let judge = issue_role(&db, "judge", Some("review")).await.unwrap();
        let auth = |token: &str| {
            let mut h = HeaderMap::new();
            h.insert("authorization", format!("Bearer {token}").parse().unwrap());
            h
        };
        let poll = |token: &str, role: &str| {
            next_model_job(
                State(state.clone()),
                auth(token),
                Json(Pull { role: role.into() }),
            )
        };
        assert!(start(plan()).await.is_err());
        let _ = poll(&token, "analysis").await.unwrap();
        let _ = poll(&judge, "review").await.unwrap();
        let mut wrong = plan();
        wrong.packet["reports"][0]["failed"] = json!(0);
        assert!(start(wrong).await.is_err());
        sqlx::query("INSERT INTO model_spend VALUES(?,1)")
            .bind(now / 86400)
            .execute(db.pool())
            .await
            .unwrap();
        assert!(start(plan()).await.is_err());
        sqlx::query("DELETE FROM model_spend")
            .execute(db.pool())
            .await
            .unwrap();
        // A new contradictory receipt for R1 disappears from the next
        // snapshot, so the newest failure and the approved packet look unchanged.
        let mut conflict = e.run.clone();
        conflict.failed = 0;
        conflict.passed += 1;
        let conflict_id = identify(&key().device, &conflict);
        crate::evidence::ingest(&db, &key().device, &[conflict], now)
            .await
            .unwrap();
        crate::evidence::ingest(&db, &key().device, &[newer], now)
            .await
            .unwrap();
        assert!(matches!(
            preview(State(state.clone()), owner(), Json(key())).await,
            Err(AuthError::Conflict(_))
        ));
        assert!(matches!(start(plan()).await, Err(AuthError::Conflict(_))));
        assert!(
            board(State(state.clone()), owner()).await.unwrap().0["tasks"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        // Restore the synthetic fixture to continue the valid launch path.
        sqlx::query("DELETE FROM report_receipts WHERE device=? AND report_id=?")
            .bind(&key().device)
            .bind(conflict_id)
            .execute(db.pool())
            .await
            .unwrap();
        let mission = start(plan()).await.unwrap().0;
        assert!(start(plan()).await.is_err());
        let inventory = board(State(state.clone()), owner()).await.unwrap().0;
        assert_eq!(inventory["tasks"][0]["evidence"], data);
        let claimed = poll(&token, "analysis").await.unwrap().0["task"].clone();
        assert_eq!(claimed["id"], mission["tasks"][0]);
        assert!(!claimed.to_string().contains("private-A"));
        assert!(!claimed.to_string().contains("secret-suite"));
        let send = |refs: Value| {
            progress(State(state.clone()),Path(claimed["id"].as_str().unwrap().to_string()),auth(&token),Json(Update{status:"completed".into(),image:None,revision:claimed["revision"].as_i64().unwrap(),result:json!({"hypothesis":"maybe","missing_evidence":"setup","next_check":"compare","expected_outcomes":"same","evidence_refs":refs}).to_string()}))
        };
        assert!(send(json!(["R1", "R9"])).await.is_err());
        assert!(poll(&judge, "review").await.unwrap().0["task"].is_null());
        assert!(send(json!(["R1", "R2"])).await.is_ok());
        let brief = poll(&judge, "review").await.unwrap().0["task"].clone();
        assert_eq!(brief["inputs"][0]["id"], claimed["id"]);
        assert!(!brief.to_string().contains("private-A"));

        // The complete graph can disappear well before R1 ages out.
        let id = mission["mission"].as_str().unwrap().to_string();
        let mut conn = db.pool().acquire().await.unwrap();
        sqlx::query("UPDATE work_items SET status='completed'")
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::query(
            "WITH RECURSIVE nums(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM nums WHERE n<100)
            INSERT INTO work_items(id,title,instructions,status,created,updated)
            SELECT 'recent-'||n,'recent','','completed',?,? FROM nums",
        )
        .bind(now + 100)
        .bind(now + 100)
        .execute(&mut *conn)
        .await
        .unwrap();
        prune(&mut conn).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM mission_steps")
                .fetch_one(&mut *conn)
                .await
                .unwrap(),
            0
        );
        sqlx::query("DELETE FROM model_spend")
            .execute(&mut *conn)
            .await
            .unwrap();
        drop(conn);
        let mut replay = plan();
        replay.id = id.clone();
        assert!(
            matches!(start(replay).await,Err(AuthError::Conflict(message)) if message.contains("already submitted"))
        );
        let ordinary = Mission {
            id: id.clone(),
            title: "ordinary".into(),
            goal: "check".into(),
            analysts: vec!["alpha".into()],
            reviewer: "judge".into(),
            max_claims: 2,
            backup: None,
            revision_criteria: None,
            not_before: None,
        };
        assert!(
            matches!(super::super::launch(State(state.clone()),SteppedUpSession(owner()),Json(ordinary)).await,Err(AuthError::Conflict(message)) if message.contains("already submitted"))
        );
        assert!(start(plan()).await.is_ok());
        let mut conn = db.pool().acquire().await.unwrap();
        let expires =
            sqlx::query_scalar::<_, i64>("SELECT expires FROM mission_receipts WHERE mission=?")
                .bind(&id)
                .fetch_one(&mut *conn)
                .await
                .unwrap();
        assert!(reserve(&mut conn, &id, expires).await.is_err());
        assert!(reserve(&mut conn, &id, expires + 1).await.is_ok());
    }
}
