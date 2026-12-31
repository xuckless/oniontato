//! `oniontato-server`: serve, show the admin token or the backup key, make a backup or restore one.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};
use oniontato_admin_api::EXIT_WONT_START;
use oniontato_server::config::Config;
use oniontato_server::directory::Nodes;
use oniontato_server::portmap::Router;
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

#[derive(Clone, Subcommand)]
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
    /// Print the key that opens encrypted backups. Keep a copy away from this computer.
    BackupKey,
    /// Put a backup into an empty data folder (--data-dir).
    Restore {
        /// The backup file.
        backup: PathBuf,
        /// A file holding the backup key, if the backup is encrypted.
        #[arg(long)]
        key: Option<PathBuf>,
    },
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

/// How long a stop may take. The dashboard kills a server after five seconds.
const DEADLINE: Duration = Duration::from_secs(4);

/// Serves until `asked` to stop, then ends what is under way: no new connections, answers and writes finished, sockets
/// told "restarting", the tunnel's program stopped and the database checkpointed.
async fn serve_until(
    app: std::sync::Arc<App>,
    asked: impl Future<Output = Result<(), Error>>,
) -> Result<(), Error> {
    let serving = reach::serve(app.clone(), oniontato_server::router(app.clone()));
    tokio::pin!(serving);
    tokio::select! {
        // It ends by itself only when it can't serve.
        served = &mut serving => return served,
        asked = asked => asked?,
    }
    app.stopping.send_replace(true);
    let finished = async {
        serving.await?;
        app.db.checkpoint().await
    };
    match tokio::time::timeout(DEADLINE, finished).await {
        Ok(finished) => finished,
        Err(_) => {
            log::warn!("stopped before everything under way was finished");
            Ok(())
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        // Every error that gets here came before or instead of serving.
        Err(error) => {
            eprintln!("The server can't run: {error}");
            ExitCode::from(EXIT_WONT_START as u8)
        }
    }
}

async fn run() -> Result<(), Error> {
    let cli = Cli::parse();
    std::fs::create_dir_all(&cli.data_dir)?;
    // Before anything is written into the folder: it has to be empty.
    if let Some(Command::Restore { backup, key }) = &cli.command {
        let key = key
            .as_ref()
            .map(|file| backup::read_key(&std::fs::read_to_string(file)?))
            .transpose()?;
        backup::restore(backup, key, &cli.data_dir)?;
        println!("Restored. Start the server with the same --data-dir.");
        return Ok(());
    }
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
        Command::BackupKey => {
            let key = backup::key(&cli.data_dir)?;
            println!("{}", oniontato_server::app::hex(&key));
        }
        // Done above.
        Command::Restore { .. } => {}
        Command::Backup => {
            let app = App::open(config, &cli.data_dir).await?;
            println!("{}", backup::run(&app).await?.file);
        }
        Command::Serve { until_stdin_closes } => {
            let app = App::open(config, &cli.data_dir).await?;
            // Only the program itself posts in the public directory; a server made by a test never does.
            app.directory.post_to(Nodes::Public);
            // Likewise, only the program itself asks a router for anything, and only if the host chose that.
            app.portmap.ask(Router::Default);
            admin::token(&cli.data_dir)?;
            // Chat works without calls through the server, so a taken port does not stop it.
            let _turn = turn::start(&app)
                .await
                .inspect_err(|error| log::error!("calls can't be relayed: {error}"))
                .ok();
            jobs::clean_up(&app)?;
            tokio::spawn(jobs::run(app.clone()));
            tokio::spawn(calls::run(app.clone()));
            let closed = until_stdin_closes.then(stdin_closed);
            let asked = async {
                let abandoned = async {
                    match closed {
                        Some(closed) => drop(closed.await),
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    () = abandoned => Ok(()),
                    stop = stopped() => stop,
                }
            };
            serve_until(app, asked).await?;
        }
    }
    Ok(())
}
