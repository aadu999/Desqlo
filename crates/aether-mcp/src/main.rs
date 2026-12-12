use aether_mcp::{AetherMcpServer, ClientConfig};
use anyhow::Result;
use clap::Parser;

#[derive(Parser)]
#[command(name = "aether-mcp", about = "Desqlo Aether MCP stdio server")]
struct Args {
    #[arg(
        long,
        env = "DESQLO_SERVER_URL",
        default_value = "http://127.0.0.1:8090"
    )]
    server: String,

    #[arg(long, env = "DESQLO_USERNAME", default_value = "admin")]
    username: String,

    #[arg(long, env = "DESQLO_PASSWORD")]
    password: String,

    #[arg(long, env = "DESQLO_EXPECTED_FINGERPRINT")]
    fingerprint: Option<String>,

    /// Local JSON list of allowed device IDs, fingerprints and access levels.
    #[arg(long, env = "DESQLO_FLEET_POLICY", conflicts_with = "fingerprint")]
    fleet_policy: Option<std::path::PathBuf>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let config = ClientConfig {
        server_url: args.server,
        username: args.username,
        password: args.password,
        expected_fingerprint: args.fingerprint,
    };
    let mut server = match args.fleet_policy {
        Some(path) => {
            let policy = aether_mcp::FleetPolicy::parse(&std::fs::read_to_string(path)?)?;
            AetherMcpServer::with_fleet(config, policy)?
        }
        None => AetherMcpServer::new(config),
    };
    server.run_stdio().await
}
