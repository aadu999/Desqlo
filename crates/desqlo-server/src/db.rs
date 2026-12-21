use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteRow};
use sqlx::{FromRow, Row, SqlitePool};
use thiserror::Error;
use uuid::Uuid;

const ENROLL_TOKEN_TTL_SECS: i64 = 86_400;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("entropy generation failed: {0}")]
    Entropy(String),
    #[error(
        "admin user '{0}' already exists; Desqlo supports a single owner (re-run with that username to reset its password)"
    )]
    AdminExists(String),
}

#[derive(Debug, Clone)]
pub struct AdminUser {
    pub id: String,
    pub username: String,
    pub password_hash: String,
    pub created_at: i64,
}

impl<'r> FromRow<'r, SqliteRow> for AdminUser {
    fn from_row(row: &'r SqliteRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            username: row.try_get("username")?,
            password_hash: row.try_get("password_hash")?,
            created_at: row.try_get("created_at")?,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PasskeyRecord {
    pub id: String,
    pub label: String,
    pub cred_id: String,
    #[serde(skip_serializing)]
    pub cred_json: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

impl<'r> FromRow<'r, SqliteRow> for PasskeyRecord {
    fn from_row(row: &'r SqliteRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            label: row.try_get("label")?,
            cred_id: row.try_get("cred_id")?,
            cred_json: row.try_get("cred_json")?,
            created_at: row.try_get("created_at")?,
            last_used_at: row.try_get("last_used_at")?,
        })
    }
}

#[derive(Debug, Clone)]
pub struct SessionRecord {
    pub id: String,
    pub user_id: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub stepup_verified_at: Option<i64>,
}

impl<'r> FromRow<'r, SqliteRow> for SessionRecord {
    fn from_row(row: &'r SqliteRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            user_id: row.try_get("user_id")?,
            created_at: row.try_get("created_at")?,
            expires_at: row.try_get("expires_at")?,
            stepup_verified_at: row.try_get("stepup_verified_at")?,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceRecord {
    pub id: String,
    pub label: String,
    pub ed25519_pk_b64: String,
    pub fingerprint: String,
    pub hostname: String,
    pub os: String,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
    pub quarantined: bool,
    pub access_revision: i64,
    #[serde(skip)]
    pub summary: Option<String>,
}

impl<'r> FromRow<'r, SqliteRow> for DeviceRecord {
    fn from_row(row: &'r SqliteRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            label: row.try_get("label")?,
            ed25519_pk_b64: row.try_get("ed25519_pk_b64")?,
            fingerprint: row.try_get("fingerprint")?,
            hostname: row.try_get("hostname")?,
            os: row.try_get("os")?,
            created_at: row.try_get("created_at")?,
            last_seen_at: row.try_get("last_seen_at")?,
            quarantined: row.try_get("quarantined")?,
            access_revision: row.try_get("access_revision")?,
            summary: row.try_get("summary")?,
        })
    }
}

#[derive(Debug, Clone)]
pub struct Database {
    pool: SqlitePool,
}

pub fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub(crate) fn generate_token_hex(byte_len: usize) -> Result<String, DbError> {
    let mut buf = vec![0u8; byte_len];
    getrandom::fill(&mut buf).map_err(|e| DbError::Entropy(e.to_string()))?;
    let mut out = String::with_capacity(byte_len * 2);
    for b in buf {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    Ok(out)
}

impl Database {
    /// Opens (or creates) the SQLite database at `path` and initializes all schema tables.
    pub async fn open(path: &Path) -> Result<Self, DbError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            tokio::fs::create_dir_all(parent).await?;
        }

        let opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true);

        let pool = SqlitePoolOptions::new()
            .max_connections(5)
            .connect_with(opts)
            .await?;

        let db = Self { pool };
        db.migrate().await?;
        Ok(db)
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    async fn migrate(&self) -> Result<(), DbError> {
        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS admin_users (
                id TEXT PRIMARY KEY,
                username TEXT UNIQUE NOT NULL,
                password_hash TEXT NOT NULL,
                created_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS passkeys (
                id TEXT PRIMARY KEY,
                label TEXT NOT NULL,
                cred_id TEXT UNIQUE NOT NULL,
                cred_json TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                last_used_at INTEGER
            );
            CREATE TABLE IF NOT EXISTS sessions (
                id TEXT PRIMARY KEY,
                user_id TEXT NOT NULL REFERENCES admin_users(id) ON DELETE CASCADE,
                created_at INTEGER NOT NULL,
                expires_at INTEGER NOT NULL,
                stepup_verified_at INTEGER
            );
            CREATE TABLE IF NOT EXISTS devices (
                id TEXT PRIMARY KEY,
                label TEXT NOT NULL,
                ed25519_pk_b64 TEXT NOT NULL,
                fingerprint TEXT NOT NULL,
                hostname TEXT NOT NULL DEFAULT '',
                os TEXT NOT NULL DEFAULT '',
                created_at INTEGER NOT NULL,
                last_seen_at INTEGER
            );
            CREATE TABLE IF NOT EXISTS delegates (
                name TEXT PRIMARY KEY, secret_hash BLOB NOT NULL UNIQUE, expires INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS work_items (
                id TEXT PRIMARY KEY, title TEXT NOT NULL, instructions TEXT NOT NULL,
                assignee TEXT, status TEXT NOT NULL, result TEXT NOT NULL DEFAULT '',
                revision INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL, updated INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS model_roles (
                name TEXT PRIMARY KEY REFERENCES delegates(name) ON DELETE CASCADE,
                role TEXT NOT NULL CHECK(role IN ('analysis','review'))
            );
            CREATE TABLE IF NOT EXISTS model_jobs (
                task_id TEXT PRIMARY KEY REFERENCES work_items(id) ON DELETE CASCADE,
                role TEXT NOT NULL, target TEXT
            );
            CREATE TABLE IF NOT EXISTS model_spend (
                day INTEGER PRIMARY KEY, cents INTEGER NOT NULL CHECK(cents>=0)
            );
            CREATE TABLE IF NOT EXISTS worker_claims (
                day INTEGER NOT NULL, role TEXT NOT NULL, claims INTEGER NOT NULL,
                PRIMARY KEY(day,role)
            );
            CREATE TABLE IF NOT EXISTS advisor_usage (day INTEGER PRIMARY KEY, calls INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS mission_steps (
                mission TEXT NOT NULL, step TEXT NOT NULL,
                task_id TEXT UNIQUE NOT NULL REFERENCES model_jobs(task_id) ON DELETE CASCADE,
                PRIMARY KEY (mission,step)
            );
            -- Independent of task pruning. Retain only an opaque key and expiry.
            CREATE TABLE IF NOT EXISTS mission_receipts (
                mission TEXT PRIMARY KEY, expires INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS mission_receipt_expiry ON mission_receipts(expires);
            INSERT OR IGNORE INTO mission_receipts(mission,expires)
                SELECT mission,max(created)+86400 FROM mission_steps
                JOIN work_items ON task_id=id GROUP BY mission;
            CREATE TABLE IF NOT EXISTS incident_jobs (
                task_id TEXT PRIMARY KEY REFERENCES model_jobs(task_id) ON DELETE CASCADE,
                device TEXT NOT NULL, suite TEXT NOT NULL, opened INTEGER NOT NULL,
                evidence TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS mission_backup (
                mission TEXT PRIMARY KEY, brief TEXT UNIQUE NOT NULL REFERENCES model_jobs(task_id) ON DELETE CASCADE,
                backup TEXT NOT NULL, retried TEXT, original TEXT, failed_at INTEGER
            );
            CREATE TABLE IF NOT EXISTS model_polls (
                name TEXT PRIMARY KEY REFERENCES model_roles(name) ON DELETE CASCADE,
                seen INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS model_schedule (
                task_id TEXT PRIMARY KEY REFERENCES model_jobs(task_id) ON DELETE CASCADE,
                due INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS job_inputs (
                task_id TEXT NOT NULL REFERENCES model_jobs(task_id) ON DELETE CASCADE,
                source TEXT NOT NULL,
                PRIMARY KEY(task_id,source)
            );
            CREATE INDEX IF NOT EXISTS job_input_source ON job_inputs(source);
            CREATE TABLE IF NOT EXISTS worker_presence (
                name TEXT PRIMARY KEY REFERENCES delegates(name) ON DELETE CASCADE,
                image TEXT NOT NULL, seen INTEGER NOT NULL
            );
            CREATE TRIGGER IF NOT EXISTS clear_rotated_worker AFTER UPDATE OF secret_hash ON delegates
              BEGIN DELETE FROM worker_presence WHERE name=OLD.name; END;
            CREATE TABLE IF NOT EXISTS isolated_jobs (
                task_id TEXT PRIMARY KEY REFERENCES work_items(id) ON DELETE CASCADE,
                image TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS recovery_cases (
                id TEXT PRIMARY KEY, device TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
                suite TEXT NOT NULL, opened INTEGER NOT NULL, created INTEGER NOT NULL,
                baseline INTEGER NOT NULL, original TEXT, total INTEGER NOT NULL, failed INTEGER NOT NULL,
                expected TEXT NOT NULL, note TEXT NOT NULL, task TEXT, title TEXT, closed INTEGER, passed_at INTEGER
            );
            CREATE UNIQUE INDEX IF NOT EXISTS pending_check ON recovery_cases(device,suite) WHERE closed IS NULL;
            CREATE TABLE IF NOT EXISTS fleet_incidents (
                device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
                alert TEXT NOT NULL, opened INTEGER NOT NULL, cleared INTEGER
            );
            CREATE UNIQUE INDEX IF NOT EXISTS active_incident ON fleet_incidents(device_id,alert) WHERE cleared IS NULL;
            CREATE INDEX IF NOT EXISTS recent_incident ON fleet_incidents(cleared);
            CREATE TABLE IF NOT EXISTS model_feedback (
                task_id TEXT PRIMARY KEY REFERENCES model_jobs(task_id) ON DELETE CASCADE,
                name TEXT NOT NULL REFERENCES model_roles(name) ON DELETE CASCADE,
                useful INTEGER CHECK(useful IN (0,1))
            );
            CREATE INDEX IF NOT EXISTS feedback_worker ON model_feedback(name,useful);
            CREATE TRIGGER IF NOT EXISTS rated_task AFTER UPDATE OF useful ON model_feedback
              BEGIN UPDATE work_items SET revision=revision+1 WHERE id=NEW.task_id; END;
            CREATE TABLE IF NOT EXISTS test_reports (
                device_id TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,
                summary TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS report_receipts (
                device TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
                report_id TEXT NOT NULL, suite TEXT NOT NULL, finished INTEGER NOT NULL,
                received INTEGER, current INTEGER NOT NULL,
                PRIMARY KEY(device,report_id)
            );
            CREATE INDEX IF NOT EXISTS receipt_order ON report_receipts(device,suite,finished);
            -- Remember receipts at the clearing transaction, including reports
            -- between watcher ticks. A later arrival in the same Unix second
            -- must remain eligible to open a distinct incident. Only Failed
            -- alerts consult this set. Receipt eviction bounds its lifetime.
            CREATE TABLE IF NOT EXISTS cleared_receipts (
                device TEXT NOT NULL, report_id TEXT NOT NULL,
                PRIMARY KEY(device,report_id),
                FOREIGN KEY(device,report_id) REFERENCES report_receipts(device,report_id) ON DELETE CASCADE
            );
            -- Upgrade retained episodes only where second-resolution timing
            -- unambiguously places receipt before clearance.
            INSERT OR IGNORE INTO cleared_receipts(device,report_id)
                SELECT r.device,r.report_id FROM fleet_incidents i
                JOIN report_receipts r ON r.device=i.device_id
                    AND r.suite=json_extract(i.alert,'$.failed')
                WHERE i.cleared IS NOT NULL AND r.received>i.opened AND r.received<i.cleared;
            CREATE TRIGGER IF NOT EXISTS remember_cleared_receipts AFTER UPDATE OF cleared ON fleet_incidents
            WHEN OLD.cleared IS NULL AND NEW.cleared IS NOT NULL
            BEGIN
                INSERT OR IGNORE INTO cleared_receipts(device,report_id)
                SELECT device,report_id FROM report_receipts
                WHERE device=NEW.device_id AND suite=json_extract(NEW.alert,'$.failed')
                    AND received BETWEEN NEW.opened AND NEW.cleared;
            END;
            CREATE TABLE IF NOT EXISTS rejected_receipts (
                device TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
                report_id TEXT NOT NULL, received INTEGER NOT NULL, finished INTEGER NOT NULL,
                PRIMARY KEY(device,report_id)
            );
            CREATE TABLE IF NOT EXISTS receipt_floor (
                device TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE, finished INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS incident_sources (
                device TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
                alert TEXT NOT NULL, opened INTEGER NOT NULL, failure TEXT NOT NULL,
                PRIMARY KEY(device,alert,opened)
            );
            CREATE TRIGGER IF NOT EXISTS remove_source AFTER DELETE ON fleet_incidents
            BEGIN DELETE FROM incident_sources WHERE device=OLD.device_id AND alert=OLD.alert AND opened=OLD.opened; END;
            CREATE TABLE IF NOT EXISTS recovery_evidence (
                id TEXT PRIMARY KEY REFERENCES recovery_cases(id) ON DELETE CASCADE,
                source TEXT NOT NULL, rerun TEXT
            );
            CREATE TABLE IF NOT EXISTS device_access (
                fingerprint TEXT PRIMARY KEY,
                quarantined INTEGER NOT NULL,
                revision INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS enroll_tokens (
                token TEXT PRIMARY KEY,
                label TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                expires_at INTEGER NOT NULL,
                used_at INTEGER
            );
            "#,
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Creates the single owner account or updates its password. Fails with
    /// [`DbError::AdminExists`] if an admin with a different username already exists.
    pub async fn upsert_admin(
        &self,
        username: &str,
        password_hash: &str,
    ) -> Result<AdminUser, DbError> {
        let now = unix_now_secs();
        let new_id = Uuid::new_v4().to_string();
        let mut tx = self.pool.begin().await?;

        let other: Option<(String,)> =
            sqlx::query_as("SELECT username FROM admin_users WHERE username <> ? LIMIT 1")
                .bind(username)
                .fetch_optional(&mut *tx)
                .await?;
        if let Some((existing,)) = other {
            tx.rollback().await?;
            return Err(DbError::AdminExists(existing));
        }

        sqlx::query(
            r#"
            INSERT INTO admin_users (id, username, password_hash, created_at)
            VALUES (?, ?, ?, ?)
            ON CONFLICT(username) DO UPDATE SET password_hash = excluded.password_hash
            "#,
        )
        .bind(&new_id)
        .bind(username)
        .bind(password_hash)
        .bind(now)
        .execute(&mut *tx)
        .await?;

        let user = sqlx::query_as::<_, AdminUser>(
            "SELECT id, username, password_hash, created_at FROM admin_users WHERE username = ?",
        )
        .bind(username)
        .fetch_one(&mut *tx)
        .await?;

        // Rotating the owner password also invalidates prior browser logins.
        // Device enrollment, passkeys and the agent's browser pin are separate.
        sqlx::query("DELETE FROM sessions WHERE user_id = ?")
            .bind(&user.id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(user)
    }

    pub async fn get_admin_by_username(
        &self,
        username: &str,
    ) -> Result<Option<AdminUser>, DbError> {
        let row = sqlx::query_as::<_, AdminUser>(
            "SELECT id, username, password_hash, created_at FROM admin_users WHERE username = ?",
        )
        .bind(username)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn get_admin_by_id(&self, id: &str) -> Result<Option<AdminUser>, DbError> {
        let row = sqlx::query_as::<_, AdminUser>(
            "SELECT id, username, password_hash, created_at FROM admin_users WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn get_primary_admin(&self) -> Result<Option<AdminUser>, DbError> {
        let row = sqlx::query_as::<_, AdminUser>(
            "SELECT id, username, password_hash, created_at FROM admin_users ORDER BY created_at ASC LIMIT 1",
        )
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn create_session(
        &self,
        user_id: &str,
        ttl_secs: i64,
        stepup_verified_at: Option<i64>,
    ) -> Result<SessionRecord, DbError> {
        let now = unix_now_secs();
        let expires_at = now.saturating_add(ttl_secs);
        let id = generate_token_hex(32)?;

        sqlx::query(
            r#"
            INSERT INTO sessions (id, user_id, created_at, expires_at, stepup_verified_at)
            VALUES (?, ?, ?, ?, ?)
            "#,
        )
        .bind(&id)
        .bind(user_id)
        .bind(now)
        .bind(expires_at)
        .bind(stepup_verified_at)
        .execute(&self.pool)
        .await?;

        Ok(SessionRecord {
            id,
            user_id: user_id.to_string(),
            created_at: now,
            expires_at,
            stepup_verified_at,
        })
    }

    pub async fn get_valid_session(
        &self,
        session_id: &str,
        now_secs: i64,
    ) -> Result<Option<SessionRecord>, DbError> {
        let row = sqlx::query_as::<_, SessionRecord>(
            r#"
            SELECT id, user_id, created_at, expires_at, stepup_verified_at
            FROM sessions
            WHERE id = ? AND expires_at > ?
            "#,
        )
        .bind(session_id)
        .bind(now_secs)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn set_session_stepup_at(
        &self,
        session_id: &str,
        ts: Option<i64>,
    ) -> Result<(), DbError> {
        sqlx::query("UPDATE sessions SET stepup_verified_at = ? WHERE id = ?")
            .bind(ts)
            .bind(session_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn delete_session(&self, session_id: &str) -> Result<bool, DbError> {
        let result = sqlx::query("DELETE FROM sessions WHERE id = ?")
            .bind(session_id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() != 0)
    }

    pub async fn insert_passkey(
        &self,
        id: &str,
        label: &str,
        cred_id: &str,
        cred_json: &str,
    ) -> Result<(), DbError> {
        let now = unix_now_secs();
        sqlx::query(
            r#"
            INSERT INTO passkeys (id, label, cred_id, cred_json, created_at, last_used_at)
            VALUES (?, ?, ?, ?, ?, NULL)
            "#,
        )
        .bind(id)
        .bind(label)
        .bind(cred_id)
        .bind(cred_json)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Convenience helper for integration tests inserting synthetic passkeys.
    pub async fn insert_test_passkey(
        &self,
        id: &str,
        label: &str,
        cred_id: &str,
        cred_json: &str,
    ) -> Result<(), DbError> {
        self.insert_passkey(id, label, cred_id, cred_json).await
    }

    pub async fn count_passkeys(&self) -> Result<i64, DbError> {
        let (count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM passkeys")
            .fetch_one(&self.pool)
            .await?;
        Ok(count)
    }

    pub async fn list_passkeys(&self) -> Result<Vec<PasskeyRecord>, DbError> {
        let rows = sqlx::query_as::<_, PasskeyRecord>(
            "SELECT id, label, cred_id, cred_json, created_at, last_used_at FROM passkeys ORDER BY created_at ASC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn delete_passkey(&self, id: &str) -> Result<bool, DbError> {
        let res = sqlx::query("DELETE FROM passkeys WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn update_passkey_usage(
        &self,
        id: &str,
        cred_json: Option<&str>,
        last_used_at: i64,
    ) -> Result<(), DbError> {
        if let Some(json) = cred_json {
            sqlx::query("UPDATE passkeys SET cred_json = ?, last_used_at = ? WHERE id = ?")
                .bind(json)
                .bind(last_used_at)
                .bind(id)
                .execute(&self.pool)
                .await?;
        } else {
            sqlx::query("UPDATE passkeys SET last_used_at = ? WHERE id = ?")
                .bind(last_used_at)
                .bind(id)
                .execute(&self.pool)
                .await?;
        }
        Ok(())
    }

    pub async fn create_enroll_token(&self, label: &str) -> Result<String, DbError> {
        self.issue_enrollment(label, ENROLL_TOKEN_TTL_SECS).await
    }

    pub async fn create_pairing_token(&self, label: &str) -> Result<String, DbError> {
        self.issue_enrollment(label, 300).await
    }

    async fn issue_enrollment(&self, label: &str, ttl: i64) -> Result<String, DbError> {
        let now = unix_now_secs();
        let expires_at = now.saturating_add(ttl);
        let secret = generate_token_hex(24)?;
        let token = format!("DESQLO_ENROLL_{secret}");

        sqlx::query(
            r#"
            INSERT INTO enroll_tokens (token, label, created_at, expires_at, used_at)
            VALUES (?, ?, ?, ?, NULL)
            "#,
        )
        .bind(&token)
        .bind(label)
        .bind(now)
        .bind(expires_at)
        .execute(&self.pool)
        .await?;

        Ok(token)
    }

    /// Atomically marks an unexpired, unused enrollment token as used and creates the device row.
    pub async fn consume_enroll_token_and_create_device(
        &self,
        token: &str,
        ed25519_pk_b64: &str,
        fingerprint: &str,
        hostname: &str,
        os: &str,
    ) -> Result<Option<DeviceRecord>, DbError> {
        let now = unix_now_secs();
        let mut tx = self.pool.begin().await?;

        let updated: Option<(String,)> = sqlx::query_as(
            r#"
            UPDATE enroll_tokens
            SET used_at = ?
            WHERE token = ? AND used_at IS NULL AND expires_at > ?
            RETURNING label
            "#,
        )
        .bind(now)
        .bind(token)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await?;

        let Some((label,)) = updated else {
            tx.rollback().await?;
            return Ok(None);
        };

        let device_id = Uuid::new_v4().to_string();
        sqlx::query(
            r#"
            INSERT INTO devices (id, label, ed25519_pk_b64, fingerprint, hostname, os, created_at, last_seen_at)
            VALUES (?, ?, ?, ?, ?, ?, ?, NULL)
            "#,
        )
        .bind(&device_id)
        .bind(&label)
        .bind(ed25519_pk_b64)
        .bind(fingerprint)
        .bind(hostname)
        .bind(os)
        .bind(now)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        self.get_device(&device_id).await
    }

    /// Compare-and-set by enrollment and key. All aliases of the same key share the block.
    pub(crate) async fn set_quarantine(
        &self,
        id: &str,
        fingerprint: &str,
        revision: i64,
        blocked: bool,
    ) -> Result<bool, DbError> {
        let result = sqlx::query(r#"
            INSERT INTO device_access (fingerprint, quarantined, revision)
            SELECT fingerprint, ?, ? + 1 FROM devices
            WHERE id = ? AND fingerprint = ?
              AND COALESCE((SELECT revision FROM device_access WHERE fingerprint = devices.fingerprint), 0) = ?
            ON CONFLICT(fingerprint) DO UPDATE SET
              quarantined = excluded.quarantined, revision = excluded.revision
        "#).bind(blocked).bind(revision).bind(id).bind(fingerprint).bind(revision)
            .execute(&self.pool).await?;
        Ok(result.rows_affected() == 1)
    }

    pub async fn list_devices(&self) -> Result<Vec<DeviceRecord>, DbError> {
        let rows = sqlx::query_as::<_, DeviceRecord>(
            r#"
            SELECT id, label, ed25519_pk_b64, fingerprint, hostname, os, created_at, last_seen_at,
                   COALESCE(quarantined, 0) AS quarantined, COALESCE(revision, 0) AS access_revision, summary
            FROM devices LEFT JOIN device_access USING (fingerprint)
            LEFT JOIN test_reports ON test_reports.device_id = devices.id
            ORDER BY created_at ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows)
    }

    pub async fn get_device(&self, device_id: &str) -> Result<Option<DeviceRecord>, DbError> {
        let row = sqlx::query_as::<_, DeviceRecord>(
            r#"
            SELECT id, label, ed25519_pk_b64, fingerprint, hostname, os, created_at, last_seen_at,
                   COALESCE(quarantined, 0) AS quarantined, COALESCE(revision, 0) AS access_revision, summary
            FROM devices LEFT JOIN device_access USING (fingerprint)
            LEFT JOIN test_reports ON test_reports.device_id = devices.id
            WHERE id = ?
            "#,
        )
        .bind(device_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row)
    }

    pub async fn touch_device_seen(&self, device_id: &str, now_secs: i64) -> Result<(), DbError> {
        sqlx::query("UPDATE devices SET last_seen_at = ? WHERE id = ?")
            .bind(now_secs)
            .bind(device_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
