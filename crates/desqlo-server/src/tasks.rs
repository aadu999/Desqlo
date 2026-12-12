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

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/tasks", get(board).post(create))
        .route("/api/tasks/{id}", post(edit))
        .route("/api/delegate", get(inbox))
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
    if !(1..=40).contains(&name.len())
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    {
        return Err(AuthError::BadRequest(
            "Use 1–40 letters, digits, underscores or hyphens".into(),
        ));
    }
    let token = crate::db::generate_token_hex(32)?;
    sqlx::query("INSERT INTO delegates VALUES(?,?,?) ON CONFLICT(name) DO UPDATE SET secret_hash=excluded.secret_hash,expires=excluded.expires")
        .bind(name).bind(Sha256::digest(token.as_bytes()).to_vec()).bind(unix_now_secs()+86400)
        .execute(db.pool()).await.map_err(DbError::from)?;
    Ok(token)
}

pub async fn revoke(db: &Database, name: &str) -> Result<(), DbError> {
    let mut tx = db.pool().begin().await?;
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
    tx.commit().await?;
    Ok(())
}

fn task(row: SqliteRow) -> Value {
    json!({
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

async fn board(
    State(s): State<AppState>,
    _: AuthenticatedSession,
) -> Result<Json<Value>, AuthError> {
    let workers: Vec<String> =
        sqlx::query_scalar("SELECT name FROM delegates WHERE expires>? ORDER BY name")
            .bind(unix_now_secs())
            .fetch_all(s.db.pool())
            .await
            .map_err(DbError::from)?;
    let runners=sqlx::query(
        "SELECT name,image,seen,EXISTS(SELECT 1 FROM work_items WHERE assignee=name AND status IN ('queued','running')) AS busy
         FROM worker_presence JOIN delegates USING(name) WHERE expires>? AND seen>? ORDER BY name")
        .bind(unix_now_secs()).bind(unix_now_secs()-45).fetch_all(s.db.pool()).await.map_err(DbError::from)?
        .into_iter().map(|r|json!({"name":r.get::<String,_>("name"),"image":r.get::<String,_>("image"),"busy":r.get::<bool,_>("busy")})).collect::<Vec<_>>();
    let rows = sqlx::query(
        "SELECT *, (SELECT image FROM isolated_jobs WHERE task_id=id) AS image FROM work_items ORDER BY status IN ('draft','queued','running') DESC,updated DESC,rowid DESC LIMIT 200")
        .fetch_all(s.db.pool()).await.map_err(DbError::from)?;
    Ok(Json(
        json!({"runners":runners,"delegates":workers,"tasks":rows.into_iter().map(task).collect::<Vec<_>>()}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewTask {
    title: String,
    instructions: String,
    assignee: Option<String>,
    image: Option<String>,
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
    if !valid(&input.title, 120) || !valid(&input.instructions, 4000) {
        return Err(AuthError::BadRequest(
            "Enter a title and instructions within the size limits.".into(),
        ));
    }
    let now = unix_now_secs();
    let mut tx =
        s.db.pool()
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(DbError::from)?;
    let mut assignee = input.assignee;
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
    let row = sqlx::query(
        "INSERT INTO work_items(id,title,instructions,assignee,status,created,updated)
        SELECT ?,?,?,?,?,?,? WHERE (? IS NULL OR EXISTS(SELECT 1 FROM delegates WHERE name=? AND expires>?))
        AND (SELECT count(*) FROM work_items WHERE status IN ('draft','queued','running')) < 100 RETURNING *")
        .bind(Uuid::new_v4().to_string()).bind(input.title.trim()).bind(input.instructions.trim()).bind(&assignee)
        .bind(if assignee.is_some() { "queued" } else { "draft" }).bind(now).bind(now)
        .bind(&assignee).bind(&assignee).bind(now).fetch_optional(&mut *tx).await.map_err(DbError::from)?
        .ok_or_else(||AuthError::Conflict("Delegate unavailable or 100 active tasks reached".into()))?;
    let mut created = task(row);
    if let Some(image) = input.image {
        sqlx::query("INSERT INTO isolated_jobs VALUES (?,?)")
            .bind(created["id"].as_str())
            .bind(&image)
            .execute(&mut *tx)
            .await
            .map_err(DbError::from)?;
        created["image"] = json!(image);
    }
    sqlx::query(
        "DELETE FROM work_items WHERE id IN (
          SELECT id FROM work_items WHERE status IN ('completed','failed','cancelled')
          ORDER BY updated DESC,rowid DESC LIMIT -1 OFFSET 100)",
    )
    .execute(&mut *tx)
    .await
    .map_err(DbError::from)?;
    tx.commit().await.map_err(DbError::from)?;
    Ok(Json(created))
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Edit {
    Assign { revision: i64, assignee: String },
    Cancel { revision: i64 },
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
            WHERE id=? AND revision=? AND status IN ('draft','queued') AND NOT EXISTS (SELECT 1 FROM isolated_jobs WHERE task_id=id) AND EXISTS(SELECT 1 FROM delegates WHERE name=? AND expires>?)")
            .bind(&assignee).bind(now).bind(id).bind(revision).bind(&assignee).bind(now).execute(s.db.pool()).await,
        Edit::Cancel { revision } => sqlx::query(
            "UPDATE work_items SET status='cancelled',revision=revision+1,updated=? WHERE id=? AND revision=? AND status IN ('draft','queued','running')")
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
        sqlx::query_scalar("SELECT name FROM delegates WHERE secret_hash=? AND expires>?")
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

async fn progress(
    State(s): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<Update>,
) -> Result<Json<Value>, AuthError> {
    let before = match input.status.as_str() {
        "running" if input.result.is_empty() => "queued",
        "completed" | "failed" if valid(&input.result, 4000) => "running",
        _ => {
            return Err(AuthError::BadRequest(
                "Claim first and provide a short result on completion or failure".into(),
            ));
        }
    };
    let now = unix_now_secs();
    let row = sqlx::query(
        "UPDATE work_items SET status=?,result=?,updated=?,revision=revision+1
        WHERE id=? AND revision=? AND status=? AND (SELECT image FROM isolated_jobs WHERE task_id=id) IS ? AND assignee=(SELECT name FROM delegates WHERE secret_hash=? AND expires>?) RETURNING *")
        .bind(input.status).bind(input.result).bind(now).bind(id).bind(input.revision).bind(before).bind(input.image)
        .bind(credential(&headers)?).bind(now).fetch_optional(s.db.pool()).await.map_err(DbError::from)?.ok_or_else(changed)?;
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
         SELECT name,?,? FROM delegates WHERE secret_hash=? AND expires>?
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
