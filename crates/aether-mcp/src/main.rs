use aether_mcp::{AetherMcpServer, ClientConfig};
use anyhow::Result;
use clap::Parser;

#[derive(Debug, Parser)]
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
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let mut server = AetherMcpServer::new(ClientConfig {
        server_url: args.server,
        username: args.username,
        password: args.password,
        expected_fingerprint: args.fingerprint,
    });
    server.run_stdio().await
}
