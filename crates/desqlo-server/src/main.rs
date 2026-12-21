mod anywhere;
mod direct;
mod edge;
mod outbound;
mod stun;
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
    // Relay deployments do not open the application database.
    match &cli.command {
        Commands::RelayInit {
            host,
            dir,
            port,
            ip,
        } => return anywhere::init(host, dir, *port, *ip),
        Commands::Relay { dir, public, bind } => {
            return tokio::select! {
                result = anywhere::listen(dir,*public,*bind) => result,
                _ = shutdown_signal() => Ok(()),
            };
        }
        _ => {}
    }
    let db = Database::open(&cli.db).await?;

    match cli.command {
        Commands::RelayInit { .. } | Commands::Relay { .. } => unreachable!(),
        Commands::InitAdmin { username, password } => {
            let pw = match password {
                Some(p) => p,
                None => read_password_from_stdin(&username)?,
            };
            init_admin(&db, &username, &pw).await?;
            println!("Initialized admin user '{username}'.");
        }
        Commands::ResetAdmin => {
            let owner = db.get_primary_admin().await?.ok_or("no owner to reset")?;
            let password = read_password_from_stdin(&owner.username)?;
            if password.chars().count() < 12 || password.contains(['\r', '\n', '\0']) {
                return Err("use at least 12 characters on one line".into());
            }
            init_admin(&db, &owner.username, &password).await?;
            println!("Password rotated. Sign in again.");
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
            let direct = direct::Settings::parse(&cmd)?;
            let link = anywhere::Link::from_command(&cmd)?;
            let config = cmd
                .into_serve_config(cli.db)
                .ok_or("invalid serve command")?;
            let listen_addr = config.listen_addr;
            let state = AppState::new(db, config)?;
            tokio::spawn(watch::run(state.clone()));
            let app = build_app_router(state).layer(TraceLayer::new_for_http());

            let listener = TcpListener::bind(listen_addr).await?;
            let https = match direct {
                Some(settings) => Some(settings.bind().await?),
                None => None,
            };
            println!("desqlo-server listening on http://{listen_addr}");
            let (stop, mut stopped) = tokio::sync::watch::channel(());
            let tls_stop = stopped.clone();
            let http = axum::serve(
                listener,
                app.clone()
                    .into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(async move {
                let _ = stopped.changed().await;
            });
            let serve = async {
                if let Some(https) = https {
                    let secure = async move {
                        if let Some(link) = link {
                            let (ready, started) = tokio::sync::oneshot::channel();
                            let mut closing = tls_stop.clone();
                            let connector = link.run(ready);
                            tokio::pin!(connector);
                            // Do not contact ACME before the relay accepts this gateway.
                            tokio::select! {
                                _ = closing.changed()=>return Ok(()),
                                result=&mut connector=>return result,
                                ok=started=>ok.map_err(|_|std::io::Error::other("relay stopped"))?,
                            }
                            tokio::select! {
                                result=&mut connector=>result,
                                result=https.run(app,tls_stop)=>result,
                            }
                        } else {
                            https.run(app, tls_stop).await
                        }
                    };
                    tokio::try_join!(async { http.await }, secure)?;
                } else {
                    http.await?;
                }
                std::io::Result::Ok(())
            };
            tokio::pin!(serve);
            tokio::select! {
                result = &mut serve => result?,
                _ = shutdown_signal() => {
                    drop(stop);
                    match tokio::time::timeout(std::time::Duration::from_secs(4), serve).await {
                        Ok(result) => result?,
                        Err(_) => eprintln!("gateway shutdown drain timed out"),
                    }
                }
            }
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
