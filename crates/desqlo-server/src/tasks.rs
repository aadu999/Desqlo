//! Owner task board and scoped delegate inboxes. No device or shell authority.
use crate::{
    AppState, AuthError, AuthenticatedSession, Database, DbError, SteppedUpSession, unix_now_secs,
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{Row, sqlite::SqliteRow};
use uuid::Uuid;

mod incident;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/advisor",
            get(crate::advisor::info).post(crate::advisor::ask),
        )
        .route(
            "/api/recoveries",
            get(crate::recovery::list).post(crate::recovery::change),
        )
        .route("/api/missions/evidence/preview", post(incident::preview))
        .route("/api/missions/evidence", post(incident::launch))
        .route("/api/missions", post(launch))
        .route("/api/missions/{id}/stop", post(stop_mission))
        .route("/api/tasks", get(board).post(create))
        .route("/api/tasks/{id}", post(edit))
        .route("/api/delegate", get(inbox))
        .route("/api/delegate/next", post(next_model_job))
        .route("/api/delegate/heartbeat", post(heartbeat))
        .route("/api/delegate/{id}", post(progress))
        .layer(DefaultBodyLimit::max(16384))
        .layer(axum::middleware::map_response(
            |mut response: axum::response::Response| async move {
                response.headers_mut().insert(
                    axum::http::header::CACHE_CONTROL,
                    axum::http::HeaderValue::from_static("no-store"),
                );
                response
            },
        ))
}

pub async fn issue(db: &Database, name: &str) -> Result<String, AuthError> {
    issue_role(db, name, None).await
}

pub async fn issue_role(
    db: &Database,
    name: &str,
    role: Option<&str>,
) -> Result<String, AuthError> {
    if !matches!(role, None | Some("analysis" | "review")) {
        return Err(AuthError::BadRequest("Invalid role".into()));
    }
    if !(1..=40).contains(&name.len())
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    {
        return Err(AuthError::BadRequest(
            "Use 1–40 letters, digits, underscores or hyphens".into(),
        ));
    }
    let mut tx = db
        .pool()
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(DbError::from)?;
    let old: Option<Option<String>> = sqlx::query_scalar(
        "SELECT role FROM delegates LEFT JOIN model_roles USING(name) WHERE name=?",
    )
    .bind(name)
    .fetch_optional(&mut *tx)
    .await
    .map_err(DbError::from)?;
    if old.is_some_and(|r| r.as_deref() != role) {
        return Err(AuthError::Conflict(
            "Revoke the existing delegate before changing its role".into(),
        ));
    }
    let token = crate::db::generate_token_hex(32)?;
    sqlx::query("INSERT INTO delegates VALUES(?,?,?) ON CONFLICT(name) DO UPDATE SET secret_hash=excluded.secret_hash,expires=excluded.expires")
        .bind(name).bind(Sha256::digest(token.as_bytes()).to_vec()).bind(unix_now_secs()+86400)
        .execute(&mut *tx).await.map_err(DbError::from)?;
    sqlx::query("DELETE FROM model_polls WHERE name=?")
        .bind(name)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from)?;
    if let Some(role) = role {
        sqlx::query("INSERT OR IGNORE INTO model_roles VALUES(?,?)")
            .bind(name)
            .bind(role)
            .execute(&mut *tx)
            .await
            .map_err(DbError::from)?;
    }
    tx.commit().await.map_err(DbError::from)?;
    Ok(token)
}

pub async fn revoke(db: &Database, name: &str) -> Result<(), DbError> {
    let mut tx = db.pool().begin().await?;
    sqlx::query("DELETE FROM mission_backup WHERE backup=? AND retried IS NULL")
        .bind(name)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM delegates WHERE name=?")
        .bind(name)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE work_items SET status=CASE WHEN status='running' OR EXISTS(SELECT 1 FROM isolated_jobs WHERE task_id=id) THEN 'cancelled' ELSE 'draft' END,
        assignee=CASE WHEN status='queued' THEN NULL ELSE assignee END,revision=revision+1,updated=?
        WHERE assignee=? AND status IN ('queued','running')",
    )
    .bind(unix_now_secs())
    .bind(name)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE work_items SET status='cancelled',revision=revision+1,updated=? WHERE status='waiting' AND id IN (SELECT task_id FROM model_jobs WHERE target=?)")
        .bind(unix_now_secs()).bind(name).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

fn task(row: SqliteRow) -> Value {
    json!({
        "rateable":row.try_get::<bool,_>("rateable").unwrap_or(false),
        "useful":row.try_get::<Option<bool>,_>("useful").ok().flatten(),
        "backup":row.try_get::<String,_>("backup").ok(),
        "retried":row.try_get::<String,_>("retried").ok(),
        "original_worker":row.try_get::<String,_>("original_worker").ok(),
        "mission":row.try_get::<String,_>("mission").ok(),
        "role":row.try_get::<String,_>("role").ok(),
        "target":row.try_get::<String,_>("target").ok(),
        "depends_on":row.try_get::<String,_>("deps").ok().map(|v|v.split(',').map(String::from).collect::<Vec<_>>()).unwrap_or_default(),
        "not_before":row.try_get::<i64,_>("due").ok(),
        "scheduled":row.try_get::<bool,_>("scheduled").unwrap_or(false),
        "stalled":row.try_get::<bool,_>("stalled").unwrap_or(false),
        "blocked":row.try_get::<bool,_>("blocked").unwrap_or(false),
        "image": row.try_get::<Option<String>,_>("image").ok().flatten(),
        "id": row.get::<String,_>("id"),
        "title": row.get::<String,_>("title"),
        "instructions": row.get::<String,_>("instructions"),
        "assignee": row.get::<Option<String>,_>("assignee"),
        "status": row.get::<String,_>("status"),
        "result": row.get::<String,_>("result"),
        "revision": row.get::<i64,_>("revision"),
        "created": row.get::<i64,_>("created"),
        "updated": row.get::<i64,_>("updated")
    })
}

// Only task IDs and fixed reason codes may reach unattended event collectors.
pub async fn supervision(
    db: &Database,
    now: i64,
) -> Result<std::collections::BTreeMap<String, String>, sqlx::Error> {
    let rows=sqlx::query_as::<_,(String,String)>(
        "WITH risks AS (
          SELECT w.id, CASE
            WHEN w.status='running' AND w.updated<=?1-300 THEN 'stalled'
            WHEN w.status='waiting' AND EXISTS (
              SELECT 1 FROM job_inputs i LEFT JOIN work_items p ON p.id=i.source
              WHERE i.task_id=w.id AND (p.id IS NULL OR p.status IN ('failed','cancelled'))) THEN 'blocked'
            WHEN w.status='waiting' AND max(w.created,coalesce(s.due,0))<=?1-60
              AND NOT EXISTS (SELECT 1 FROM job_inputs i LEFT JOIN work_items p ON p.id=i.source
                WHERE i.task_id=w.id AND (p.status IS NOT 'completed' OR p.updated>?1-60))
              AND NOT EXISTS (
                SELECT 1 FROM model_roles r JOIN delegates d USING(name) LEFT JOIN model_polls q USING(name)
                WHERE d.expires>?1 AND r.role=j.role AND (j.target IS NULL OR j.target=r.name)
                  AND (q.seen>?1-45 OR EXISTS (SELECT 1 FROM work_items b WHERE b.assignee=r.name AND b.status='running' AND b.updated>?1-300))
                  AND (j.role!='review' OR NOT EXISTS (SELECT 1 FROM job_inputs i JOIN work_items p ON p.id=i.source WHERE i.task_id=w.id AND p.assignee=r.name)))
              THEN 'unavailable'
          END AS reason
          FROM work_items w JOIN model_jobs j ON j.task_id=w.id LEFT JOIN model_schedule s ON s.task_id=w.id
          WHERE w.status IN ('waiting','running')
        ) SELECT id,reason FROM risks WHERE reason IS NOT NULL")
        .bind(now).fetch_all(db.pool()).await?;
    Ok(rows.into_iter().collect())
}

async fn board(
    State(s): State<AppState>,
    _: AuthenticatedSession,
) -> Result<Json<Value>, AuthError> {
    let workers: Vec<String> =
        sqlx::query_scalar("SELECT name FROM delegates WHERE expires>? AND name NOT IN (SELECT name FROM model_roles) ORDER BY name")
            .bind(unix_now_secs())
            .fetch_all(s.db.pool())
            .await
            .map_err(DbError::from)?;
    let now = unix_now_secs();
    let models = sqlx::query(
        "SELECT name,role,seen,
         (SELECT count(useful) FROM model_feedback f WHERE f.name=model_roles.name) AS rated,
         (SELECT count(*) FROM model_feedback f WHERE f.name=model_roles.name AND useful=1) AS helpful,
         (SELECT updated FROM work_items WHERE assignee=name AND status='running') AS claimed
         FROM model_roles JOIN delegates USING(name) LEFT JOIN model_polls USING(name)
         WHERE expires>? ORDER BY name",
    )
        .bind(unix_now_secs()).fetch_all(s.db.pool()).await.map_err(DbError::from)?
        .into_iter()
        .map(|r| {
            let seen = r.get::<Option<i64>,_>("seen");
            let state = match r.get::<Option<i64>,_>("claimed") {
                Some(t) if t <= now - 300 => "Stalled",
                Some(_) => "Busy",
                None if seen.is_some_and(|t| t > now - 45) => "Recently polled",
                None => "No recent poll",
            };
            json!({"rated":r.get::<i64,_>("rated"),"helpful":r.get::<i64,_>("helpful"),"name": r.get::<String,_>("name"), "role": r.get::<String,_>("role"),"state":state,"last_poll":seen})
        })
        .collect::<Vec<_>>();
    let runners=sqlx::query(
        "SELECT name,image,seen,EXISTS(SELECT 1 FROM work_items WHERE assignee=name AND status IN ('queued','running')) AS busy
         FROM worker_presence JOIN delegates USING(name) WHERE expires>? AND seen>? ORDER BY name")
        .bind(unix_now_secs()).bind(unix_now_secs()-45).fetch_all(s.db.pool()).await.map_err(DbError::from)?
        .into_iter().map(|r|json!({"name":r.get::<String,_>("name"),"image":r.get::<String,_>("image"),"busy":r.get::<bool,_>("busy")})).collect::<Vec<_>>();
    let rows = sqlx::query(
        "WITH RECURSIVE blocked(id) AS (
            SELECT id FROM work_items WHERE status IN ('failed','cancelled')
            UNION
            SELECT i.task_id FROM job_inputs i JOIN blocked b ON i.source=b.id
            JOIN work_items child ON child.id=i.task_id WHERE child.status='waiting'
         )
         SELECT w.*,m.role,m.target,s.due,(SELECT evidence FROM incident_jobs WHERE task_id=w.id) AS local_evidence,bk.backup,bk.retried,bk.original AS original_worker,
         (f.task_id IS NOT NULL AND w.status IN ('completed','failed')) AS rateable, f.useful,(SELECT mission FROM mission_steps WHERE task_id=w.id) AS mission,COALESCE(w.status='waiting' AND s.due>?,0) AS scheduled,
         (m.role IS NOT NULL AND w.status='running' AND w.updated<=?) AS stalled,(SELECT image FROM isolated_jobs WHERE task_id=w.id) AS image,
         (SELECT group_concat(source) FROM job_inputs WHERE task_id=w.id) AS deps,
         (w.status='waiting' AND w.id IN (SELECT id FROM blocked)) AS blocked
         FROM work_items w LEFT JOIN model_jobs m ON m.task_id=w.id LEFT JOIN model_schedule s ON s.task_id=w.id LEFT JOIN model_feedback f ON f.task_id=w.id
         LEFT JOIN mission_steps ms ON ms.task_id=w.id LEFT JOIN mission_backup bk ON bk.mission=ms.mission ORDER BY status IN ('draft','queued','running','waiting') DESC,updated DESC,w.rowid DESC LIMIT 200").bind(now).bind(now-300)
        .fetch_all(s.db.pool()).await.map_err(DbError::from)?;
    let risks = supervision(&s.db, now).await.map_err(DbError::from)?;
    let routing = if let Some(policy) = &s.routing {
        let spent = sqlx::query_scalar::<_, i64>("SELECT cents FROM model_spend WHERE day=?")
            .bind(now / 86400)
            .fetch_optional(s.db.pool())
            .await
            .map_err(DbError::from)?
            .unwrap_or_default();
        json!({"daily_cents":policy.daily_cents,"spent_cents":spent,"workers":policy.workers})
    } else {
        Value::Null
    };
    let usage=sqlx::query_as::<_,(i64,String,i64)>("SELECT day,role,claims FROM worker_claims WHERE day BETWEEN ? AND ? ORDER BY day DESC,role")
        .bind(now/86400-29).bind(now/86400).fetch_all(s.db.pool()).await.map_err(DbError::from)?
        .into_iter().map(|(day,role,claims)|json!({"day":day,"role":role,"claims":claims})).collect::<Vec<_>>();
    Ok(Json(
        json!({"routing":routing,"risks":risks,"usage":usage,"day":now/86400,"models":models,"runners":runners,"delegates":workers,"tasks":rows.into_iter().map(incident::owner_task).collect::<Vec<_>>()}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewTask {
    title: String,
    instructions: String,
    assignee: Option<String>,
    image: Option<String>,
    role: Option<String>,
    #[serde(default)]
    depends_on: Vec<String>,
    not_before: Option<i64>,
}

fn valid(text: &str, max: usize) -> bool {
    !text.trim().is_empty()
        && text.len() <= max
        && !text
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
}

fn changed() -> AuthError {
    AuthError::Conflict("Task or delegate unavailable. Refresh the board.".into())
}

async fn create(
    State(s): State<AppState>,
    _: SteppedUpSession,
    Json(input): Json<NewTask>,
) -> Result<Json<Value>, AuthError> {
    let now = unix_now_secs();
    let mut tx =
        s.db.pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(DbError::from)?;
    let created = insert_task(&mut tx, input, now, s.routing.as_deref()).await?;
    prune(&mut tx).await?;
    tx.commit().await.map_err(DbError::from)?;
    Ok(Json(created))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mission {
    id: String,
    title: String,
    goal: String,
    analysts: Vec<String>,
    reviewer: String,
    max_claims: usize,
    backup: Option<String>,
    revision_criteria: Option<String>,
    not_before: Option<i64>,
}

// All steps become visible together. A worker can neither expand the graph nor
// redirect a finding to another identity.
async fn launch(
    State(s): State<AppState>,
    _: SteppedUpSession,
    Json(plan): Json<Mission>,
) -> Result<Json<Value>, AuthError> {
    let id = Uuid::parse_str(&plan.id)
        .map_err(|_| AuthError::BadRequest("Invalid mission ID".into()))?
        .to_string();
    let revise = plan.revision_criteria.is_some();
    if !valid(&plan.title, 96)
        || !valid(&plan.goal, 3600)
        || !(1..=2).contains(&plan.analysts.len())
        || plan
            .revision_criteria
            .as_ref()
            .is_some_and(|c| !valid(c, 500) || plan.analysts.len() != 2 || plan.goal.len() > 3100)
        || plan.max_claims
            != plan.analysts.len() + 1 + usize::from(revise) + usize::from(plan.backup.is_some())
        || plan.analysts.iter().any(|a| a == &plan.reviewer)
        || (plan.analysts.len() == 2 && plan.analysts[0] == plan.analysts[1])
    {
        return Err(AuthError::BadRequest(
            "Use a short goal, distinct workers and a matching claim limit.".into(),
        ));
    }
    let mut tx =
        s.db.pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(DbError::from)?;
    let now = unix_now_secs();
    incident::reserve(&mut tx, &id, now).await?;
    if let Some(backup) = &plan.backup
        && (plan.analysts.contains(backup) || backup == &plan.reviewer ||
            !backup_allowed(&s, backup) ||
            !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM model_roles JOIN delegates USING(name) WHERE name=? AND role='analysis' AND expires>?)")
                .bind(backup).bind(now).fetch_one(&mut *tx).await.map_err(DbError::from)?)
    {
        return Err(AuthError::BadRequest(
            "Choose a distinct active backup analyst allowed by the gateway policy.".into(),
        ));
    }
    let mut parents = Vec::<String>::new();
    let planner = &plan.analysts[0];
    let mut steps = vec![(
        planner,
        "Plan",
        "Propose the shortest practical plan. Cite supplied evidence, dependencies and missing facts. Do not claim work has been performed.",
    )];
    if let Some(second) = plan.analysts.get(1) {
        if revise {
            steps.push((second,"Critique","Assess the plan against each acceptance criterion. Cite the exact gaps and propose specific corrections."));
            steps.push((planner,"Revision","Revise the plan using the critique. Explain which gaps remain. Never invent evidence to satisfy a criterion."));
        } else {
            steps.push((second,"Challenge","Independently challenge assumptions. Identify failure modes and propose a check that could disprove the leading explanation."));
        }
    }
    steps.push((&plan.reviewer,"Brief","Evaluate the final proposal independently against the goal and any acceptance criteria. Reject unsupported claims and unmet criteria. Summarize evidence, uncertainty, the next action and any decision the owner must make."));
    let criteria = plan
        .revision_criteria
        .as_ref()
        .map(|c| format!("\n\nAcceptance criteria\n{c}"))
        .unwrap_or_default();
    for (worker, step, prompt) in steps {
        let review = step == "Brief";
        let task = NewTask {
            title: format!("{} · {step}", plan.title.trim()),
            instructions: format!(
                "{prompt}\n\nGoal and context supplied by the owner\n{}{criteria}",
                plan.goal.trim()
            ),
            role: Some(if review { "review" } else { "analysis" }.into()),
            assignee: Some(worker.clone()),
            image: None,
            not_before: plan.not_before,
            depends_on: if review || revise {
                parents.clone()
            } else {
                vec![]
            },
        };
        let created = insert_task(&mut tx, task, now, s.routing.as_deref()).await?;
        let task_id = created["id"].as_str().unwrap();
        let added =
            sqlx::query("INSERT OR IGNORE INTO mission_steps(mission,step,task_id) VALUES(?,?,?)")
                .bind(&id)
                .bind(step)
                .bind(task_id)
                .execute(&mut *tx)
                .await
                .map_err(DbError::from)?;
        if added.rows_affected() != 1 {
            return Err(AuthError::Conflict(
                "Mission already submitted. Check the task board.".into(),
            ));
        }
        parents.push(task_id.to_owned());
    }
    if let Some(backup) = plan.backup {
        sqlx::query("INSERT INTO mission_backup(mission,brief,backup) VALUES(?,?,?)")
            .bind(&id)
            .bind(parents.last())
            .bind(backup)
            .execute(&mut *tx)
            .await
            .map_err(DbError::from)?;
    }
    prune(&mut tx).await?;
    tx.commit().await.map_err(DbError::from)?;
    Ok(Json(json!({"mission":id,"tasks":parents})))
}

async fn stop_mission(
    State(s): State<AppState>,
    _: SteppedUpSession,
    Path(id): Path<String>,
    Json(_): Json<Stop>,
) -> Result<StatusCode, AuthError> {
    let result=sqlx::query("UPDATE work_items SET status='cancelled',updated=?,revision=revision+1
        WHERE status IN ('waiting','running') AND id IN (SELECT task_id FROM mission_steps WHERE mission=?)")
        .bind(unix_now_secs()).bind(id).execute(s.db.pool()).await.map_err(DbError::from)?;
    if result.rows_affected() == 0 {
        return Err(changed());
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stop {}

async fn insert_task(
    tx: &mut sqlx::SqliteConnection,
    input: NewTask,
    now: i64,
    policy: Option<&crate::routing::Policy>,
) -> Result<Value, AuthError> {
    if !valid(&input.title, 120) || !valid(&input.instructions, 4000) {
        return Err(AuthError::BadRequest(
            "Enter a title and instructions within the size limits.".into(),
        ));
    }
    let mut assignee = input.assignee;
    let role = input.role.as_deref();
    if !matches!(role, None | Some("analysis" | "review"))
        || (role.is_some() && input.image.is_some())
        || (role.is_none() && !input.depends_on.is_empty())
        || (role == Some("review") && input.depends_on.is_empty())
        || input.depends_on.len() > 8
        || input
            .depends_on
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            != input.depends_on.len()
    {
        return Err(AuthError::BadRequest(
            "Select a valid model role and up to eight distinct inputs. Review requires an input."
                .into(),
        ));
    }
    if input
        .not_before
        .is_some_and(|due| role.is_none() || due <= now || due > now + 30 * 86400)
    {
        return Err(AuthError::BadRequest(
            "Choose a future AI task start within 30 days.".into(),
        ));
    }
    let mut target = None;
    if let Some(role) = role {
        target = assignee.take();
        let eligible: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM delegates JOIN model_roles USING(name)
            WHERE expires>?1 AND role=?2 AND (?3 IS NULL OR name=?3)
              AND (?4 IS NULL OR EXISTS (SELECT 1 FROM json_each(?4) route
                WHERE json_extract(route.value,'$.name')=model_roles.name
                  AND json_extract(route.value,'$.role')=model_roles.role)))",
        )
        .bind(now)
        .bind(role)
        .bind(&target)
        .bind(policy.map(|p| json!(p.workers).to_string()))
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from)?;
        if !eligible {
            return Err(changed());
        }
    }
    if let Some(image) = &input.image {
        // Choose only fresh workers with this exact local image. Never fall back to manual work.
        assignee=Some(sqlx::query_scalar::<_,String>(
           "SELECT name FROM worker_presence JOIN delegates USING(name)
            WHERE image=? AND seen>? AND expires>? AND (? IS NULL OR name=?)
            AND NOT EXISTS (SELECT 1 FROM work_items WHERE assignee=name AND status IN ('queued','running'))
            ORDER BY seen DESC,name LIMIT 1")
            .bind(image).bind(now-45).bind(now).bind(&assignee).bind(&assignee)
            .fetch_optional(&mut *tx).await.map_err(DbError::from)?
            .ok_or_else(||AuthError::Conflict("No idle worker for that image".into()))?);
    }
    let initial = match (role.is_some(), assignee.is_some()) {
        (true, _) => "waiting",
        (_, true) => "queued",
        _ => "draft",
    };
    let row = sqlx::query(
        "INSERT INTO work_items(id,title,instructions,assignee,status,created,updated)
        SELECT ?,?,?,?,?,?,? WHERE (? IS NULL OR EXISTS(SELECT 1 FROM delegates WHERE name=? AND expires>? AND name NOT IN (SELECT name FROM model_roles)))
        AND (SELECT count(*) FROM work_items WHERE status IN ('draft','queued','running','waiting')) < 100 RETURNING *")
        .bind(Uuid::new_v4().to_string()).bind(input.title.trim()).bind(input.instructions.trim()).bind(&assignee)
        .bind(initial).bind(now).bind(now)
        .bind(&assignee).bind(&assignee).bind(now).fetch_optional(&mut *tx).await.map_err(DbError::from)?
        .ok_or_else(||AuthError::Conflict("Delegate unavailable or 100 active tasks reached".into()))?;
    let mut created = task(row);
    if let Some(role) = role {
        let id = created["id"].as_str().unwrap();
        sqlx::query("INSERT INTO model_jobs VALUES(?,?,?)")
            .bind(id)
            .bind(role)
            .bind(&target)
            .execute(&mut *tx)
            .await
            .map_err(DbError::from)?;
        if let Some(due) = input.not_before {
            sqlx::query("INSERT INTO model_schedule VALUES(?,?)")
                .bind(id)
                .bind(due)
                .execute(&mut *tx)
                .await
                .map_err(DbError::from)?;
        }
        for parent in &input.depends_on {
            let inserted=sqlx::query("INSERT INTO job_inputs SELECT ?,id FROM work_items WHERE id=? AND id<>?
                AND status NOT IN ('failed','cancelled') AND (?<>'review' OR ? IS NULL OR assignee IS NOT ?)")
                .bind(id).bind(parent).bind(id).bind(role).bind(&target).bind(&target)
                .execute(&mut *tx).await.map_err(DbError::from)?;
            if inserted.rows_affected() != 1 {
                return Err(changed());
            }
        }
        created["not_before"] = json!(input.not_before);
        created["scheduled"] = json!(input.not_before.is_some());
        created["role"] = json!(role);
        created["target"] = json!(target);
        created["depends_on"] = json!(input.depends_on);
    }
    if let Some(image) = input.image {
        sqlx::query("INSERT INTO isolated_jobs VALUES (?,?)")
            .bind(created["id"].as_str())
            .bind(&image)
            .execute(&mut *tx)
            .await
            .map_err(DbError::from)?;
        created["image"] = json!(image);
    }
    Ok(created)
}

async fn prune(tx: &mut sqlx::SqliteConnection) -> Result<(), AuthError> {
    sqlx::query(
        "DELETE FROM work_items WHERE id IN (
          SELECT id FROM work_items WHERE status IN ('completed','failed','cancelled')
          AND id NOT IN (SELECT source FROM job_inputs JOIN work_items ON task_id=id WHERE status IN ('waiting','running'))
          ORDER BY updated DESC,rowid DESC LIMIT -1 OFFSET 100)",
    )
    .execute(&mut *tx)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Edit {
    Assign { revision: i64, assignee: String },
    Cancel { revision: i64 },
    Requeue { revision: i64 },
    Rate { revision: i64, useful: bool },
    Unrate { revision: i64 },
}

async fn edit(
    State(s): State<AppState>,
    _: SteppedUpSession,
    Path(id): Path<String>,
    Json(input): Json<Edit>,
) -> Result<StatusCode, AuthError> {
    let now = unix_now_secs();
    let updated = match input {
        Edit::Assign { revision, assignee } => sqlx::query(
            "UPDATE work_items SET assignee=?,status='queued',revision=revision+1,updated=?
            WHERE id=? AND revision=? AND status IN ('draft','queued') AND NOT EXISTS (SELECT 1 FROM isolated_jobs WHERE task_id=id) AND EXISTS(SELECT 1 FROM delegates WHERE name=? AND expires>? AND name NOT IN (SELECT name FROM model_roles))")
            .bind(&assignee).bind(now).bind(id).bind(revision).bind(&assignee).bind(now).execute(s.db.pool()).await,
        Edit::Rate { revision, .. } | Edit::Unrate { revision } => {
            let rating=match input { Edit::Rate { useful,.. }=>Some(useful), _=>None };
            sqlx::query("UPDATE model_feedback SET useful=? WHERE task_id=? AND EXISTS(
                SELECT 1 FROM work_items WHERE id=task_id AND revision=? AND status IN ('completed','failed') AND assignee=model_feedback.name)")
                .bind(rating).bind(id).bind(revision).execute(s.db.pool()).await
        },
        Edit::Requeue { revision } => sqlx::query(
            "UPDATE work_items SET status='waiting',assignee=NULL,result='',updated=?,revision=revision+1
             WHERE id=? AND revision=? AND status='running' AND updated<=?
             AND EXISTS(SELECT 1 FROM model_jobs WHERE task_id=id) AND NOT EXISTS(SELECT 1 FROM mission_steps WHERE task_id=id)")
            .bind(now).bind(id).bind(revision).bind(now-300).execute(s.db.pool()).await,
        Edit::Cancel { revision } => sqlx::query(
            "UPDATE work_items SET status='cancelled',revision=revision+1,updated=? WHERE id=? AND revision=? AND status IN ('draft','queued','running','waiting')")
            .bind(now).bind(id).bind(revision).execute(s.db.pool()).await,
    }
    .map_err(DbError::from)?;
    if updated.rows_affected() != 1 {
        return Err(changed());
    }
    Ok(StatusCode::NO_CONTENT)
}

fn credential(headers: &HeaderMap) -> Result<Vec<u8>, AuthError> {
    let token = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|t| t.len() == 64)
        .ok_or_else(|| AuthError::Unauthorized("Delegate credential required".into()))?;
    Ok(Sha256::digest(token.as_bytes()).to_vec())
}

async fn inbox(State(s): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, AuthError> {
    let mut tx = s.db.pool().begin().await.map_err(DbError::from)?;
    let name: String =
        sqlx::query_scalar("SELECT name FROM delegates WHERE secret_hash=? AND expires>? AND name NOT IN (SELECT name FROM model_roles)")
            .bind(credential(&headers)?)
            .bind(unix_now_secs())
            .fetch_optional(&mut *tx)
            .await
            .map_err(DbError::from)?
            .ok_or_else(|| AuthError::Unauthorized("Delegate expired or revoked".into()))?;
    let rows = sqlx::query(
        "SELECT *, (SELECT image FROM isolated_jobs WHERE task_id=id) AS image FROM work_items WHERE assignee=? AND status IN ('queued','running') ORDER BY created,rowid")
        .bind(&name).fetch_all(&mut *tx).await.map_err(DbError::from)?;
    Ok(Json(
        json!({"name":name,"tasks":rows.into_iter().map(task).collect::<Vec<_>>()}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    revision: i64,
    status: String,
    #[serde(default)]
    result: String,
    image: Option<String>,
}

fn backup_allowed(state: &AppState, name: &str) -> bool {
    state.routing.as_ref().is_some_and(|p| {
        p.workers
            .iter()
            .any(|w| w.name == name && w.role == "analysis")
    })
}

// Consume one mission-wide authorization only on a definitive analyst failure.
// Keep the original task ID and immutable input edges so completed work stays put.
async fn recover_analysis(
    state: &AppState,
    db: &mut sqlx::SqliteConnection,
    id: &str,
    now: i64,
) -> Result<(), sqlx::Error> {
    let Some(backup) = sqlx::query_scalar::<_, String>(
        "SELECT b.backup FROM mission_backup b JOIN mission_steps step USING(mission)
        JOIN model_jobs job ON job.task_id=step.task_id
        JOIN delegates d ON d.name=b.backup JOIN model_roles r ON r.name=d.name
        JOIN work_items brief ON brief.id=b.brief
        JOIN work_items failed ON failed.id=step.task_id
        WHERE step.task_id=? AND job.role='analysis' AND failed.status='failed' AND b.retried IS NULL
          AND d.expires>? AND r.role='analysis' AND brief.status='waiting'
          AND NOT EXISTS(SELECT 1 FROM job_inputs i LEFT JOIN work_items w ON i.source=w.id
                         WHERE i.task_id=step.task_id AND w.status IS NOT 'completed')",
    )
    .bind(id)
    .bind(now)
    .fetch_optional(&mut *db)
    .await?
    else {
        return Ok(());
    };
    if !backup_allowed(state, &backup) {
        return Ok(());
    }
    sqlx::query("UPDATE mission_backup SET retried=?,original=(SELECT assignee FROM work_items WHERE id=?),failed_at=?
        WHERE mission=(SELECT mission FROM mission_steps WHERE task_id=?)")
        .bind(id).bind(id).bind(now).bind(id).execute(&mut *db).await?;
    sqlx::query("UPDATE model_jobs SET target=? WHERE task_id=?")
        .bind(backup)
        .bind(id)
        .execute(&mut *db)
        .await?;
    sqlx::query("UPDATE work_items SET assignee=NULL,status='waiting',result='',revision=revision+1 WHERE id=?")
        .bind(id).execute(&mut *db).await?;
    Ok(())
}

async fn progress(
    State(s): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<Update>,
) -> Result<Json<Value>, AuthError> {
    let (before, after) = match input.status.as_str() {
        "running" if input.result.is_empty() => ("queued", "running"),
        "progress" if valid(&input.result, 500) => ("running", "running"),
        "completed" | "failed" if valid(&input.result, 4000) => ("running", input.status.as_str()),
        _ => {
            return Err(AuthError::BadRequest(
                "Claim first and provide a short result on completion or failure".into(),
            ));
        }
    };
    let now = unix_now_secs();
    let mut tx =
        s.db.pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(DbError::from)?;
    let secret = credential(&headers)?;
    let result = incident::result(&mut tx, &id, after, input.result, &secret, now).await?;
    let row = sqlx::query(
        "UPDATE work_items SET status=?,result=?,updated=?,revision=revision+1
        WHERE id=? AND revision=? AND status=? AND (SELECT image FROM isolated_jobs WHERE task_id=id) IS ? AND assignee=(SELECT name FROM delegates WHERE secret_hash=? AND expires>?) RETURNING *")
        .bind(after).bind(result).bind(now).bind(&id).bind(input.revision).bind(before).bind(input.image)
        .bind(secret).bind(now).fetch_optional(&mut *tx).await.map_err(DbError::from)?.ok_or_else(changed)?;
    if after == "failed" {
        recover_analysis(&s, &mut tx, &id, now)
            .await
            .map_err(DbError::from)?;
    }
    tx.commit().await.map_err(DbError::from)?;
    Ok(Json(task(row)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Heartbeat {
    image: String,
}

async fn heartbeat(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(h): Json<Heartbeat>,
) -> Result<Json<Value>, AuthError> {
    if !h.image.strip_prefix("sha256:").is_some_and(|id| {
        id.len() == 64
            && id
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    }) {
        return Err(AuthError::BadRequest(
            "Expected an immutable image ID".into(),
        ));
    }
    let now = unix_now_secs();
    let name: String = sqlx::query_scalar(
        "INSERT INTO worker_presence(name,image,seen)
         SELECT name,?,? FROM delegates WHERE secret_hash=? AND expires>? AND name NOT IN (SELECT name FROM model_roles)
         ON CONFLICT(name) DO UPDATE SET image=excluded.image, seen=excluded.seen RETURNING name",
    )
    .bind(h.image)
    .bind(now)
    .bind(credential(&headers)?)
    .bind(now)
    .fetch_optional(s.db.pool())
    .await
    .map_err(DbError::from)?
    .ok_or_else(|| AuthError::Unauthorized("Delegate expired or revoked".into()))?;
    Ok(Json(json!({"name":name})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pull {
    role: String,
}

// Claim and select evidence in one snapshot. Only previously created items can be
// dependencies, and the input set is immutable, so cycles cannot be introduced.
async fn next_model_job(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<Pull>,
) -> Result<Json<Value>, AuthError> {
    let secret = credential(&headers)?;
    let mut tx =
        s.db.pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(DbError::from)?;
    let now = unix_now_secs();
    let name: String = sqlx::query_scalar(
        "SELECT name FROM delegates JOIN model_roles USING(name)
         WHERE secret_hash=? AND expires>? AND role=?",
    )
    .bind(secret)
    .bind(now)
    .bind(&request.role)
    .fetch_optional(&mut *tx)
    .await
    .map_err(DbError::from)?
    .ok_or_else(|| AuthError::Unauthorized("Active worker role required".into()))?;
    sqlx::query(
        "INSERT INTO model_polls VALUES(?,?) ON CONFLICT(name) DO UPDATE SET seen=excluded.seen",
    )
    .bind(&name)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(DbError::from)?;
    // The immediate transaction serializes selection, claim and debit across pollers.
    let day = now / 86400;
    let mut charge = None;
    let mut routes = None;
    if let Some(policy) = &s.routing {
        let spent = sqlx::query_scalar::<_, i64>("SELECT cents FROM model_spend WHERE day=?")
            .bind(day)
            .fetch_optional(&mut *tx)
            .await
            .map_err(DbError::from)?
            .unwrap_or_default();
        let allowed: Vec<_> = policy
            .workers
            .iter()
            .filter(|w| w.role == request.role && w.cents <= policy.daily_cents - spent)
            .collect();
        let Some(worker) = allowed.iter().find(|w| w.name == name) else {
            tx.commit().await.map_err(DbError::from)?;
            return Ok(Json(json!({"task":null})));
        };
        charge = Some(worker.cents);
        routes = Some(json!(allowed).to_string());
    }
    let row = sqlx::query(
        "WITH candidates AS MATERIALIZED (
           SELECT r.name AS worker,json_extract(a.value,'$.cents') AS price,
             (SELECT count(useful) FROM model_feedback f WHERE f.name=r.name) AS rated,
             (SELECT count(*) FROM model_feedback f WHERE f.name=r.name AND useful=1) AS helpful,
             (SELECT count(*) FROM model_jobs m JOIN work_items t ON t.id=m.task_id
                WHERE m.target=r.name AND t.status='waiting') AS backlog
           FROM json_each(?1) a JOIN model_roles r ON r.name=json_extract(a.value,'$.name')
             JOIN delegates d USING(name) JOIN model_polls p USING(name)
           WHERE d.expires>?2 AND p.seen>?2-45 AND r.role=?3
             AND NOT EXISTS (SELECT 1 FROM work_items busy WHERE busy.assignee=r.name AND busy.status='running')
         )
         UPDATE work_items SET status='running',assignee=?4,updated=?2,revision=revision+1
         WHERE id=(
           SELECT w.id FROM work_items w JOIN model_jobs j ON j.task_id=w.id
           WHERE w.status='waiting' AND NOT EXISTS(SELECT 1 FROM model_schedule WHERE task_id=w.id AND due>?2)
             AND j.role=?3 AND (j.target IS NULL OR j.target=?4)
             AND (?1 IS NOT NULL OR NOT EXISTS(SELECT 1 FROM incident_jobs WHERE task_id=w.id))
             AND (?1 IS NOT NULL OR NOT EXISTS(SELECT 1 FROM mission_backup WHERE retried=w.id))
             AND NOT EXISTS (SELECT 1 FROM work_items WHERE assignee=?4 AND status='running')
             AND NOT EXISTS (
               SELECT 1 FROM job_inputs i LEFT JOIN work_items p ON i.source=p.id
               WHERE i.task_id=w.id AND (p.status IS NOT 'completed'
                 OR (j.role='review' AND p.assignee=?4)))
             AND (?1 IS NULL OR j.target IS NOT NULL OR ?4=(
               SELECT worker FROM candidates c
               WHERE ?3!='review' OR NOT EXISTS (
                 SELECT 1 FROM job_inputs i JOIN work_items src ON src.id=i.source
                 WHERE i.task_id=w.id AND src.assignee=c.worker)
               ORDER BY CASE WHEN rated>=3 THEN (helpful+1.0)/(rated+2) ELSE 0.5 END DESC,
                 backlog,price,worker LIMIT 1))
           ORDER BY w.created,w.rowid LIMIT 1
         ) RETURNING *",
    )
    .bind(routes)
    .bind(now)
    .bind(&request.role)
    .bind(&name)
    .fetch_optional(&mut *tx)
    .await
    .map_err(DbError::from)?;
    let Some(row) = row else {
        tx.commit().await.map_err(DbError::from)?;
        return Ok(Json(json!({"task":null})));
    };
    let mut item = task(row);
    // Count successful claims in the same transaction, even for later retries.
    if let Some(cents) = charge {
        sqlx::query("INSERT INTO model_spend VALUES(?,?) ON CONFLICT(day) DO UPDATE SET cents=cents+excluded.cents")
            .bind(day).bind(cents).execute(&mut *tx).await.map_err(DbError::from)?;
        sqlx::query("DELETE FROM model_spend WHERE day<?")
            .bind(day - 29)
            .execute(&mut *tx)
            .await
            .map_err(DbError::from)?;
    }
    sqlx::query("INSERT INTO worker_claims VALUES(?,?,1) ON CONFLICT(day,role) DO UPDATE SET claims=claims+1")
        .bind(day).bind(&request.role).execute(&mut *tx).await.map_err(DbError::from)?;
    sqlx::query("DELETE FROM worker_claims WHERE day<?")
        .bind(day - 29)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from)?;
    // Bind feedback to this registration at claim time. Revoking a name cascades
    // through its feedback, so a replacement never inherits the previous record.
    sqlx::query("INSERT OR REPLACE INTO model_feedback(task_id,name) VALUES(?,?)")
        .bind(item["id"].as_str())
        .bind(&name)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from)?;
    let sources = sqlx::query(
        "SELECT p.id,p.title,p.result FROM work_items p JOIN job_inputs i ON p.id=i.source
         WHERE i.task_id=? ORDER BY p.rowid",
    )
    .bind(item["id"].as_str())
    .fetch_all(&mut *tx)
    .await
    .map_err(DbError::from)?;
    let evidence:Vec<_>=sources.into_iter().map(|r| json!({
        "id":r.get::<String,_>("id"),"title":r.get::<String,_>("title"),"result":r.get::<String,_>("result")
    })).collect();
    if sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM mission_backup WHERE retried=?)")
        .bind(item["id"].as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from)?
    {
        item["instructions"] = json!(format!(
            "Recovery attempt. Rebuild this step independently from the supplied inputs. Verify assumptions and flag gaps before proposing a revised plan.\n{}",
            item["instructions"].as_str().unwrap_or_default()
        ));
    }
    item["role"] = json!(request.role);
    item["inputs"] = json!(evidence);
    tx.commit().await.map_err(DbError::from)?;
    Ok(Json(json!({"task":item})))
}

#[cfg(test)]
mod routing_tests {
    use super::*;
    use crate::{ServerConfig, routing::Policy};

    #[tokio::test]
    async fn backup_preserves_inputs_and_never_retries_review_or_a_second_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("backup.db");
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
        let policy: Policy = serde_json::from_value(json!({"daily_cents":30,"workers":[
            {"name":"standby","role":"analysis","cents":10}
        ]}))
        .unwrap();
        state.routing = Some(policy.into());
        issue_role(&db, "standby", Some("analysis")).await.unwrap();
        let mut tx = db.pool().begin().await.unwrap();
        sqlx::raw_sql("INSERT INTO work_items(id,title,instructions,assignee,status,result,created,updated) VALUES
            ('plan','Plan','','alpha','completed','original evidence',0,0),
            ('crit','Critique','','beta','failed','untrusted',0,0),
            ('end','Brief','',NULL,'waiting','',0,0);
            INSERT INTO model_jobs VALUES('plan','analysis','alpha'),('crit','analysis','beta'),('end','review','judge');
            INSERT INTO mission_steps VALUES('m','Plan','plan'),('m','Critique','crit'),('m','Brief','end');
            INSERT INTO job_inputs VALUES('crit','plan'),('end','crit');
            INSERT INTO mission_backup(mission,brief,backup) VALUES('m','end','standby');").execute(&mut *tx).await.unwrap();
        let now = unix_now_secs();
        recover_analysis(&state, &mut tx, "end", now).await.unwrap();
        recover_analysis(&state, &mut tx, "crit", now)
            .await
            .unwrap();
        let row:(String,String,String,String)=sqlx::query_as("SELECT w.status,w.result,m.target,p.result FROM work_items w
            JOIN model_jobs m ON m.task_id=w.id JOIN job_inputs i ON i.task_id=w.id JOIN work_items p ON p.id=i.source WHERE w.id='crit'")
            .fetch_one(&mut *tx).await.unwrap();
        assert_eq!(
            row,
            (
                "waiting".into(),
                "".into(),
                "standby".into(),
                "original evidence".into()
            )
        );
        sqlx::query("UPDATE work_items SET status='failed',assignee='standby' WHERE id='crit'")
            .execute(&mut *tx)
            .await
            .unwrap();
        recover_analysis(&state, &mut tx, "crit", now)
            .await
            .unwrap();
        let status: String = sqlx::query_scalar("SELECT status FROM work_items WHERE id='crit'")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(status, "failed");
    }

    #[tokio::test]
    async fn adaptive_claims_respect_ratings_role_pins_and_atomic_daily_limit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("routing.db");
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
        let policy: Policy = serde_json::from_value(json!({"daily_cents":45,"workers":[
            {"name":"alpha","role":"analysis","cents":10},
            {"name":"beta","role":"analysis","cents":15},
            {"name":"outside","role":"review","cents":1}
        ]}))
        .unwrap();
        state.routing = Some(policy.into());
        let a = issue_role(&db, "alpha", Some("analysis")).await.unwrap();
        let b = issue_role(&db, "beta", Some("analysis")).await.unwrap();
        let outside = issue_role(&db, "outside", Some("analysis")).await.unwrap();
        let poll = |token: &str| {
            let mut headers = HeaderMap::new();
            headers.insert("authorization", format!("Bearer {token}").parse().unwrap());
            let state = state.clone();
            async move {
                next_model_job(
                    State(state),
                    headers,
                    Json(Pull {
                        role: "analysis".into(),
                    }),
                )
                .await
                .unwrap()
                .0["task"]
                    .clone()
            }
        };
        let enqueue = |target: Option<&str>| {
            let task = NewTask {
                title: "Audit".into(),
                instructions: "Inspect".into(),
                role: Some("analysis".into()),
                assignee: target.map(str::to_string),
                image: None,
                depends_on: vec![],
                not_before: None,
            };
            let state = state.clone();
            async move {
                let mut conn = state.db.pool().acquire().await.unwrap();
                insert_task(&mut conn, task, unix_now_secs(), state.routing.as_deref()).await
            }
        };
        assert!(enqueue(Some("outside")).await.is_err());
        assert!(poll(&a).await.is_null());
        let first = enqueue(None).await.unwrap();
        assert!(poll(&outside).await.is_null());
        assert!(poll(&b).await.is_null());
        assert_eq!(poll(&a).await["id"], first["id"]);
        sqlx::query("UPDATE work_items SET status='completed'")
            .execute(db.pool())
            .await
            .unwrap();
        for i in 0..3 {
            let id = format!("rated{i}");
            sqlx::query("INSERT INTO work_items(id,title,instructions,status,created,updated) VALUES(?,'a','b','completed',0,0)").bind(&id).execute(db.pool()).await.unwrap();
            sqlx::query("INSERT INTO model_jobs VALUES(?,'analysis','beta')")
                .bind(&id)
                .execute(db.pool())
                .await
                .unwrap();
            sqlx::query("INSERT INTO model_feedback VALUES(?,'beta',1)")
                .bind(id)
                .execute(db.pool())
                .await
                .unwrap();
        }
        let preferred = enqueue(None).await.unwrap();
        assert!(poll(&a).await.is_null());
        assert_eq!(poll(&b).await["id"], preferred["id"]);
        sqlx::query("UPDATE work_items SET status='completed'")
            .execute(db.pool())
            .await
            .unwrap();
        enqueue(Some("alpha")).await.unwrap();
        enqueue(Some("beta")).await.unwrap();
        let (x, y) = tokio::join!(poll(&a), poll(&b));
        assert_ne!(x.is_null(), y.is_null());
        let cents: i64 = sqlx::query_scalar("SELECT sum(cents) FROM model_spend")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(cents, if x.is_null() { 40 } else { 35 });
    }
}
