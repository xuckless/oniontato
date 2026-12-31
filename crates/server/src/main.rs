//! `oniontato-server`: serve, show the admin token or the backup key, make a backup or restore one.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};
use oniontato_admin_api::EXIT_WONT_START;
use oniontato_server::backup::Occupied;
use oniontato_server::config::Config;
use oniontato_server::directory::Nodes;
use oniontato_server::portmap::Router;
use oniontato_server::{App, Error, admin, backup, calls, jobs, logs, reach, turn};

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

#[derive(Clone, clap::Args)]
struct From {
    /// The backup file.
    backup: PathBuf,
    /// The backup key or emergency kit, as a file, if the backup is encrypted.
    #[arg(long)]
    key: Option<PathBuf>,
}

impl From {
    fn key(&self) -> Result<Option<[u8; 32]>, Error> {
        let text = self.key.as_ref().map(std::fs::read_to_string).transpose()?;
        text.map(|text| backup::read_key(&text)).transpose()
    }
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
    /// Put a backup into a data folder (--data-dir).
    Restore {
        #[command(flatten)]
        from: From,
        /// Keep what is in the data folder under a dated name beside it, and restore in its place.
        #[arg(long)]
        put_aside: bool,
    },
    /// Check a backup and say what it holds, without writing anything.
    Inspect {
        #[command(flatten)]
        from: From,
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
    // Before anything is written into the data folder.
    match &cli.command {
        Some(Command::Restore { from, put_aside }) => {
            let occupied = match put_aside {
                true => Occupied::PutAside,
                false => Occupied::Refuse,
            };
            let aside = backup::restore(&from.backup, from.key()?, &cli.data_dir, occupied)?;
            if let Some(aside) = aside {
                println!("What was there is kept in {}.", aside.display());
            }
            println!("Restored. Start the server with the same --data-dir.");
            return Ok(());
        }
        Some(Command::Inspect { from }) => {
            let info = backup::inspect(&from.backup, from.key()?)?;
            println!("{}", serde_json::to_string(&info).map_err(Error::internal)?);
            return Ok(());
        }
        _ => {}
    }
    std::fs::create_dir_all(&cli.data_dir)?;
    let config = Config::load(&cli.data_dir)?;
    let level = std::env::var("RUST_LOG").unwrap_or_else(|_| config.log_level.clone());
    logs::init(&level, env_logger::Target::Stderr);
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
        Command::Restore { .. } | Command::Inspect { .. } => {}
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
