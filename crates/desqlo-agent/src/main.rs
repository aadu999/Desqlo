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
        #[arg(long)]
        token: String,
        /// Hostname to report (defaults to the system hostname).
        #[arg(long)]
        name: Option<String>,
        /// Overwrite an existing enrollment.
        #[arg(long)]
        force: bool,
    },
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
            name,
            force,
        } => {
            if config_path.exists() && !force {
                anyhow::bail!(
                    "{} already exists; pass --force to re-enroll",
                    config_path.display()
                );
            }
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
            tokio::select! {
                res = agent.run_forever() => res,
                _ = tokio::signal::ctrl_c() => Ok(()),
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
