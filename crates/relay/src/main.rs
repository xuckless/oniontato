use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::Context;
use clap::{Parser, Subcommand};
use oniontato_relay::{Limits, Names, Relay};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio::net::TcpListener;

/// Gives home servers a public HTTPS address without reading their traffic.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Where the names are stored.
    #[arg(long, env = "RELAY_DB", default_value = "relay.db", global = true)]
    db: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Serve {
        /// The relay's own domain; names are `<name>.<domain>`.
        #[arg(long, env = "RELAY_DOMAIN")]
        domain: String,
        /// PEM certificate chain of the domain itself.
        #[arg(long, env = "RELAY_CERT")]
        cert: PathBuf,
        /// PEM private key of that certificate.
        #[arg(long, env = "RELAY_KEY")]
        key: PathBuf,
        #[arg(long, env = "RELAY_LISTEN", default_value = "0.0.0.0:443")]
        listen: SocketAddr,
        #[command(flatten)]
        limits: Limits,
    },
    /// Take a name out of use; a running relay drops it within a heartbeat.
    Revoke {
        name: String,
        /// Also refuse the server that holds it, under any name.
        #[arg(long)]
        server: bool,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let cli = Cli::parse();
    let names = Names::open(&cli.db).context("can't open the name database")?;
    match cli.command {
        Command::Revoke { name, server } => names.revoke(&name.to_ascii_lowercase(), server)?,
        Command::Serve {
            domain,
            cert,
            key,
            listen,
            limits,
        } => {
            let chain = CertificateDer::pem_file_iter(&cert)
                .and_then(Iterator::collect)
                .context("can't read the certificate")?;
            let key = PrivateKeyDer::from_pem_file(&key).context("can't read the private key")?;
            let relay = Relay::new(&domain, chain, key, names, limits)?;
            let listener = TcpListener::bind(listen)
                .await
                .with_context(|| format!("can't listen on {listen}"))?;
            log::info!("relaying for {domain} on {listen}");
            relay.serve(listener).await;
        }
    }
    Ok(())
}
