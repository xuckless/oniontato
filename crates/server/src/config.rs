//! The server's own settings (`ServerConfig` of the admin API), kept in `server.json` in the data folder.

use std::net::SocketAddr;
use std::ops::Deref;
use std::path::Path;

use oniontato_admin_api::server_config::Certificate;
use oniontato_admin_api::{DashboardAccess, ServerConfig};

use crate::Error;

const FILE: &str = "server.json";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config(pub ServerConfig);

impl Deref for Config {
    type Target = ServerConfig;

    fn deref(&self) -> &ServerConfig {
        &self.0
    }
}

impl Default for Config {
    fn default() -> Self {
        Self(ServerConfig {
            listen: "0.0.0.0:8443".into(),
            domain: None,
            certificate: None,
            relay: None,
            call_port: 3478,
            max_orgs: 1,
            data_dir: String::new(),
            keep_disk_free: 5 * 1024 * 1024 * 1024,
            bandwidth_bps: 0,
            keep_awake: false,
            dashboard_access: DashboardAccess::ThisComputer as i32,
            plain_http_for_others: false,
            backup_folder: None,
            backup_every_hours: 24,
            backup_keep: 7,
            backup_encrypted: true,
            start_at_login: false,
            log_level: "info".into(),
        })
    }
}

type Rule = (&'static str, fn(&ServerConfig) -> bool, &'static str);

/// What a configuration must satisfy: the field at fault, the test and what to tell the owner.
const RULES: &[Rule] = &[
    (
        "listen",
        |c| c.listen.parse::<SocketAddr>().is_ok(),
        "Write the address as ip:port, like 0.0.0.0:8443.",
    ),
    (
        "domain",
        |c| {
            c.domain
                .as_deref()
                .is_none_or(|d| !d.is_empty() && !d.contains([':', '/', ' ']))
        },
        "Write only the host name, like chat.example.com.",
    ),
    (
        "certificate",
        |c| {
            !matches!(c.certificate, Some(Certificate::Automatic(_)))
                || c.domain.is_some()
                || c.relay.is_some()
        },
        "An automatic certificate needs a domain or a relay.",
    ),
    (
        "certificate",
        |c| c.relay.is_none() || c.certificate.is_some(),
        "A relay needs a certificate on this server.",
    ),
    (
        "call_port",
        |c| (1..=u32::from(u16::MAX)).contains(&c.call_port),
        "Choose a call port from 1 to 65535.",
    ),
    (
        "max_orgs",
        |c| c.max_orgs > 0,
        "A server holds at least one org.",
    ),
    (
        "log_level",
        |c| ["off", "error", "warn", "info", "debug"].contains(&c.log_level.as_str()),
        "The log level is off, error, warn, info or debug.",
    ),
];

impl Config {
    /// The field at fault and why, for the first rule that fails.
    pub fn problem(config: &ServerConfig) -> Option<(&'static str, &'static str)> {
        RULES
            .iter()
            .find(|(_, holds, _)| !holds(config))
            .map(|&(field, _, message)| (field, message))
    }

    pub fn load(data_dir: &Path) -> Result<Self, Error> {
        let mut config = match std::fs::read(data_dir.join(FILE)) {
            Ok(json) => Self(serde_json::from_slice(&json).map_err(Error::internal)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(e.into()),
        };
        // The folder it was read from, so that it can be moved.
        config.0.data_dir = data_dir.to_string_lossy().into_owned();
        match Self::problem(&config) {
            Some((field, message)) => {
                Err(Error::bad_request(format!("{FILE}, {field}: {message}")))
            }
            None => Ok(config),
        }
    }

    /// Takes effect at the next start.
    pub fn save(&self) -> Result<(), Error> {
        let dir = Path::new(&self.data_dir);
        let partial = dir.join("server.json.partial");
        std::fs::write(
            &partial,
            serde_json::to_vec_pretty(&self.0).map_err(Error::internal)?,
        )?;
        std::fs::rename(partial, dir.join(FILE))?;
        Ok(())
    }
}
