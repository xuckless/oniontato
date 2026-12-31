//! `oniontato-server`: serve, show the admin token, or make a backup.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use oniontato_server::config::Config;
use oniontato_server::{App, Error, admin, backup, calls, jobs, reach, turn};

#[derive(Parser)]
#[command(version, about = "The Oniontato server.")]
struct Cli {
    /// The folder of the database, files and settings.
    #[arg(
        long,
        env = "ONIONTATO_DATA",
        default_value = "oniontato-data",
        global = true
    )]
    data_dir: PathBuf,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Clone, Copy, Subcommand)]
enum Command {
    /// Run the server (the default).
    Serve {
        /// Stop when standard input closes: for whoever keeps this server as a child process, so that it never
        /// outlives them.
        #[arg(long)]
        until_stdin_closes: bool,
    },
    /// Print the token the dashboard signs in with.
    AdminToken,
    /// Make a backup now.
    Backup,
}

/// Completes when standard input has closed.
fn stdin_closed() -> tokio::sync::oneshot::Receiver<()> {
    let (done, closed) = tokio::sync::oneshot::channel();
    // A thread of its own: a read on the runtime's threads would hold up the shutdown it causes.
    std::thread::spawn(move || {
        // What is written means nothing; an error reads as closed.
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        let _ = done.send(());
    });
    closed
}

/// Until the process is asked to stop.
async fn stopped() -> Result<(), Error> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result?,
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    let cli = Cli::parse();
    std::fs::create_dir_all(&cli.data_dir)?;
    let config = Config::load(&cli.data_dir)?;
    env_logger::Builder::new()
        .filter_level(
            config
                .log_level
                .parse::<log::LevelFilter>()
                .map_err(Error::internal)?,
        )
        .parse_default_env()
        .init();
    let serve = Command::Serve {
        until_stdin_closes: false,
    };
    match cli.command.unwrap_or(serve) {
        Command::AdminToken => println!("{}", admin::token(&cli.data_dir)?),
        Command::Backup => {
            let app = App::open(config, &cli.data_dir).await?;
            println!("{}", backup::run(&app).await?.file);
        }
        Command::Serve { until_stdin_closes } => {
            let app = App::open(config, &cli.data_dir).await?;
            admin::token(&cli.data_dir)?;
            // Chat works without calls through the server, so a taken port does not stop it.
            let _turn = turn::start(&app)
                .await
                .inspect_err(|error| log::error!("calls can't be relayed: {error}"))
                .ok();
            tokio::spawn(jobs::run(app.clone()));
            tokio::spawn(calls::run(app.clone()));
            let closed = until_stdin_closes.then(stdin_closed);
            let abandoned = async {
                match closed {
                    Some(closed) => drop(closed.await),
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = abandoned => {}
                served = reach::serve(app.clone(), oniontato_server::router(app)) => served?,
                stop = stopped() => stop?,
            }
        }
    }
    Ok(())
}
