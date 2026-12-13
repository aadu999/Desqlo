mod watch;
use std::net::SocketAddr;
use std::process::ExitCode;

use clap::Parser;
use desqlo_server::cli::{Cli, Commands, add_device, init_admin, read_password_from_stdin};
use desqlo_server::{AppState, Database, build_app_router};
use tokio::net::TcpListener;
use tower_http::trace::TraceLayer;

#[tokio::main]
async fn main() -> ExitCode {
    if let Err(err) = run().await {
        eprintln!("error: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let db = Database::open(&cli.db).await?;

    match cli.command {
        Commands::InitAdmin { username, password } => {
            let pw = match password {
                Some(p) => p,
                None => read_password_from_stdin(&username)?,
            };
            init_admin(&db, &username, &pw).await?;
            println!("Initialized admin user '{username}'.");
        }
        Commands::AddDevice { label, pair } => {
            let token = if pair {
                let label = label.trim();
                if label.is_empty() || label.len() > 80 || label.chars().any(char::is_control) {
                    return Err("Use a device label within 80 bytes".into());
                }
                db.create_pairing_token(label).await?
            } else {
                add_device(&db, &label).await?
            };
            println!("{token}");
        }
        Commands::AddDelegate { name, role } => {
            println!(
                "{}",
                desqlo_server::tasks::issue_role(&db, &name, role.as_deref()).await?
            );
        }
        Commands::RevokeDelegate { name } => {
            desqlo_server::tasks::revoke(&db, &name).await?;
        }
        cmd @ Commands::Serve { .. } => {
            let config = cmd
                .into_serve_config(cli.db)
                .ok_or("invalid serve command")?;
            let listen_addr = config.listen_addr;
            let state = AppState::new(db, config)?;
            tokio::spawn(watch::run(state.clone()));
            let app = build_app_router(state).layer(TraceLayer::new_for_http());

            let listener = TcpListener::bind(listen_addr).await?;
            println!("desqlo-server listening on http://{listen_addr}");
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(shutdown_signal())
            .await?;
        }
    }

    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
