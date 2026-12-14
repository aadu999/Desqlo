use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use desqlo_agent::{AgentConfig, AgentRuntime, enroll_agent, install_user_service};
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(name = "desqlo-agent", about = "Desqlo remote access agent")]
struct Cli {
    /// Path to the agent config (defaults to the per-user config directory).
    #[arg(long, env = "DESQLO_AGENT_CONFIG", global = true)]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Generate an Ed25519 identity and register this machine with the server.
    Enroll {
        /// Server URL, e.g. https://dv.example.com or http://127.0.0.1:8090
        #[arg(long)]
        server: String,
        /// Single-use token from `desqlo-server add-device <label>`.
        #[arg(long, required_unless_present = "token_stdin")]
        token: Option<String>,
        /// Read a pairing token from a pipe without placing it on the command line.
        #[arg(long, conflicts_with = "token")]
        token_stdin: bool,
        /// Hostname to report (defaults to the system hostname).
        #[arg(long)]
        name: Option<String>,
        /// Overwrite an existing enrollment.
        #[arg(long)]
        force: bool,
    },
    /// Preview supported local launchers and desktop build support without contacting a server.
    Inspect,
    /// Run the agent in the foreground.
    Run {
        /// Disable the display while retaining local profile restrictions.
        #[arg(long)]
        headless: bool,
        /// Drop to observer at this Unix timestamp (UTC seconds).
        #[arg(long, env = "DESQLO_OPERATOR_UNTIL")]
        operator_until: Option<u64>,
    },
    /// Install and start a per-user service (systemd --user / launchd LaunchAgent).
    InstallService,
    /// Print this device's Ed25519 fingerprint.
    Fingerprint,
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    match real_main() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn real_main() -> Result<()> {
    let cli = Cli::parse();
    let config_path = match cli.config {
        Some(p) => p,
        None => AgentConfig::default_path()?,
    };

    match cli.command {
        Command::Enroll {
            server,
            token,
            token_stdin,
            name,
            force,
        } => {
            if config_path.exists() && !force {
                anyhow::bail!(
                    "{} already exists; pass --force to re-enroll",
                    config_path.display()
                );
            }
            let token = if token_stdin {
                use std::io::{IsTerminal, Read};
                let stdin = std::io::stdin();
                anyhow::ensure!(!stdin.is_terminal(), "Supply a token using a private pipe");
                let mut line = String::new();
                stdin.lock().take(129).read_to_string(&mut line)?;
                anyhow::ensure!(line.len() <= 128, "Pairing input too long");
                line
            } else {
                token.context("Missing enrollment token")?
            };
            let enrollment = enroll_agent(&server, &token, name.as_deref())?;
            enrollment.config.save(&config_path)?;
            println!(
                "Enrolled as '{}' (device {}).",
                enrollment.label, enrollment.config.device_id
            );
            println!("Config: {}", config_path.display());
            println!();
            println!("Device fingerprint (verify in the browser on first connect):");
            println!("  {}", enrollment.fingerprint);
        }
        Command::Inspect => {
            let tools: Vec<_> = desqlo_agent::local_inventory()
                .into_iter()
                .filter_map(|s| s.strip_prefix("agent-cli:").map(str::to_owned))
                .collect();
            println!(
                "{}",
                serde_json::json!({"desktop":cfg!(feature="desktop"),"wayland":cfg!(all(target_os="linux", feature="wayland")),"launchers":tools})
            );
        }
        Command::Run {
            headless,
            operator_until,
        } => {
            let config = AgentConfig::load(&config_path)?;
            println!("Device fingerprint: {}", config.fingerprint()?);
            run_agent(config, config_path, !headless, operator_until)?;
        }
        Command::InstallService => {
            AgentConfig::load(&config_path)
                .context("enroll the agent before installing the service")?;
            let exe = std::env::current_exe()?;
            let path = install_user_service(&exe, &config_path)?;
            println!("Installed and started {}", path.display());
        }
        Command::Fingerprint => {
            println!("{}", AgentConfig::load(&config_path)?.fingerprint()?);
        }
    }
    Ok(())
}

fn run_agent(
    config: AgentConfig,
    config_path: PathBuf,
    desktop: bool,
    operator_until: Option<u64>,
) -> Result<()> {
    let body = move || -> Result<()> {
        let runtime = tokio::runtime::Runtime::new()?;
        runtime.block_on(async move {
            let agent = AgentRuntime::new(config, config_path, desktop)?;
            let agent = match operator_until {
                Some(until) => agent.with_operator_deadline(until)?,
                None => agent,
            };
            #[cfg(unix)]
            let mut terminate =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
            #[cfg(unix)]
            let termination = terminate.recv();
            #[cfg(not(unix))]
            let termination = std::future::pending::<()>();
            tokio::select! {
                _ = termination => Ok(()),
                res = agent.run_forever() => res,
                signal = tokio::signal::ctrl_c() => signal.map_err(Into::into),
            }
        })
    };
    // macOS input injection must run on the main thread, so the runtime moves to a worker.
    #[cfg(target_os = "macos")]
    {
        desqlo_agent::main_thread::run(body)
    }
    #[cfg(not(target_os = "macos"))]
    {
        body()
    }
}
