use std::io::{self, BufRead, Write};
use std::net::SocketAddr;
use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::auth::{AuthError, ServerConfig, hash_password};
use crate::db::Database;

#[derive(Debug, Parser)]
#[command(name = "desqlo-server", about = "Desqlo remote access gateway server")]
pub struct Cli {
    #[arg(long, env = "DESQLO_DB_PATH", default_value = "desqlo.db")]
    pub db: PathBuf,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Initialize or update the single-owner admin user with an Argon2id password.
    InitAdmin {
        #[arg(long, default_value = "admin")]
        username: String,
        #[arg(long)]
        password: Option<String>,
    },
    /// Reset the existing local owner using a password supplied on stdin.
    ResetAdmin,
    /// Create a single-use enrollment token for a new desktop agent.
    AddDevice {
        /// Human-readable label for the device (e.g. "workstation", "macbook").
        label: String,
        /// Issue a five-minute token for interactive pairing.
        #[arg(long)]
        pair: bool,
    },
    /// Issue or rotate a named delegate's inbox credential, valid for 24 hours.
    AddDelegate {
        name: String,
        /// Restrict this credential to a text-only workflow role.
        #[arg(long,value_parser=["analysis","review"])]
        role: Option<String>,
    },
    /// Immediately disable a delegate and release queued work.
    RevokeDelegate { name: String },
    /// Provision a private, single-gateway Desqlo relay. Copy only anywhere.json to Server.
    RelayInit {
        /// The public DNS hostname pointing at this relay.
        host: String,
        #[arg(long, default_value = "desqlo-relay")]
        dir: PathBuf,
        #[arg(long, default_value_t = 9443)]
        port: u16,
        /// Optional fixed connector IP. Certificate validation still uses the hostname.
        #[arg(long)]
        ip: Option<std::net::IpAddr>,
    },
    /// Run the Desqlo public relay. No device database or browser TLS keys are needed.
    Relay {
        #[arg(long, default_value = "desqlo-relay")]
        dir: PathBuf,
        #[arg(long, default_value = "0.0.0.0:443")]
        public: SocketAddr,
        /// Interface for authenticated Server connections.
        #[arg(long, default_value = "0.0.0.0")]
        bind: std::net::IpAddr,
    },
    /// Start the HTTP/WebSocket gateway server.
    Serve {
        #[arg(long, env = "DESQLO_LISTEN_ADDR", default_value = "127.0.0.1:8090")]
        listen: SocketAddr,
        #[arg(long, env = "DESQLO_RP_ID", default_value = "localhost")]
        rp_id: String,
        #[arg(
            long,
            env = "DESQLO_RP_ORIGIN",
            default_value = "http://localhost:8090"
        )]
        rp_origin: String,
        #[arg(long, env = "DESQLO_REQUIRE_STEPUP", default_value_t = false)]
        require_stepup: bool,
        /// Expose HTTPS using Let's Encrypt production (accepts subscriber agreement).
        /// Forward public TCP 443 to this address. HTTP must stay on loopback.
        #[arg(long, requires = "acme_cache")]
        direct_https: Option<SocketAddr>,
        /// Absolute private directory for automatic certificate renewal.
        #[arg(long, requires = "direct_https")]
        acme_cache: Option<PathBuf>,
        /// Connect out to your private Desqlo relay. Both local listeners must use loopback.
        #[arg(long, requires = "direct_https")]
        relay_file: Option<PathBuf>,
    },
}

impl Commands {
    pub fn into_serve_config(self, db_path: PathBuf) -> Option<ServerConfig> {
        match self {
            Self::Serve {
                listen,
                rp_id,
                rp_origin,
                require_stepup,
                ..
            } => Some(ServerConfig {
                listen_addr: listen,
                db_path,
                rp_id,
                rp_origin,
                require_stepup,
            }),
            _ => None,
        }
    }
}

/// Hashes `password` with Argon2id and creates/updates the admin user in SQLite.
pub async fn init_admin(db: &Database, username: &str, password: &str) -> Result<(), AuthError> {
    let trimmed_user = username.trim();
    if trimmed_user.is_empty() {
        return Err(AuthError::BadRequest(
            "username must not be empty".to_string(),
        ));
    }
    let password_hash = hash_password(password)?;
    db.upsert_admin(trimmed_user, &password_hash).await?;
    Ok(())
}

/// Creates a single-use device enrollment token (`DESQLO_ENROLL_...`).
pub async fn add_device(db: &Database, label: &str) -> Result<String, AuthError> {
    let trimmed = label.trim();
    if trimmed.is_empty() {
        return Err(AuthError::BadRequest(
            "device label must not be empty".to_string(),
        ));
    }
    let token = db.create_enroll_token(trimmed).await?;
    Ok(token)
}

/// Reads a password from stdin when `--password` is omitted from `init-admin`.
pub fn read_password_from_stdin(username: &str) -> Result<String, AuthError> {
    print!("Enter password for admin '{username}': ");
    io::stdout()
        .flush()
        .map_err(|e| AuthError::Internal(format!("stdout flush failed: {e}")))?;
    let mut line = String::new();
    io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|e| AuthError::Internal(format!("failed to read password: {e}")))?;
    let password = line.trim_end_matches(&['\r', '\n'][..]).to_string();
    if password.is_empty() {
        return Err(AuthError::BadRequest(
            "password must not be empty".to_string(),
        ));
    }
    Ok(password)
}
