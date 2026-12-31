//! The server settings page: every field of `ServerConfig`, edited in place until saved.

use oniontato_admin_api::{
    AutomaticCertificate, CertificateFiles, DashboardAccess, ServerConfig,
    server_config::Certificate,
};
use oniontato_policy::{GIB, choices::LOG_LEVELS};
use oniontato_protocol::address;
use oniontato_ui_kit::choice;
use parallax::{
    prelude::*,
    widgets::generic::{Button, Select, Switch, TextField},
};

use crate::leave::{Choice, Ending};
use crate::{
    computer::KEEPS_AWAKE,
    dashboard::{Dashboard, Data, Load},
    pages::{button, muted, optional, text},
    server::{Host, Link, Then},
};

type Fresh = fn() -> Option<Certificate>;

const CERTIFICATES: [(&str, Fresh); 3] = [
    ("None: this computer, or behind a proxy", || None),
    ("Automatic (Let's Encrypt)", || {
        Some(Certificate::Automatic(AutomaticCertificate {
            contact_email: None,
        }))
    }),
    ("Your own files", || {
        Some(Certificate::Files(CertificateFiles {
            cert: String::new(),
            key: String::new(),
        }))
    }),
];

const ACCESS: [(DashboardAccess, &str); 2] = [
    (DashboardAccess::ThisComputer, "This computer only"),
    (DashboardAccess::Network, "Other computers too, over HTTPS"),
];

/// What to enter above for each way in to a server that is behind a tunnel or a proxy.
pub const WAYS_IN: [&str; 6] = [
    "Behind a tunnel or a proxy, enter its address above, as people type it. Plain http:// is only for this computer and a tailnet.",
    "Cloudflare Tunnel or ngrok: enter the https:// address it gives. Nothing else, when it runs on this computer. Cloudflare Access or a bot check in front of it blocks the app.",
    "Tailscale on its own: enter http://your-computer.your-tailnet.ts.net:8443, with the port this server listens on.",
    "Tailscale serve or funnel: enter the https://….ts.net address it prints.",
    "Caddy or nginx here: enter your https:// name. nginx must be told to set X-Forwarded-For and Host and to take 2 MB uploads, or it looks like this computer and refuses files.",
    "A proxy in a container or on another computer: also enter its IP address as the proxy.",
];

/// Said under the access list when it is open to the network.
pub const NETWORK_RISK: &str = "Anyone who can reach the server and has the admin token controls it. Without a certificate, the server still answers this computer only.";

/// Said under the switch when other computers may speak plain HTTP.
pub const PLAIN_HTTP_RISK: &str = "Anyone on the way can read server-readable channels, and the names, times and files' sizes. Turn this on only behind a proxy that does TLS.";

/// Said under the switch when backups are not encrypted.
pub const PLAIN_BACKUP_RISK: &str = "Anyone who gets a backup file can read what this server can: server-readable channels, names and times.";

/// A server setting typed as text. `get` answers None when the field doesn't apply; `set` false for a bad value.
struct Field {
    id: &'static str,
    label: &'static str,
    get: fn(&ServerConfig) -> Option<String>,
    set: fn(&mut ServerConfig, &str) -> bool,
}

fn number<T: std::str::FromStr>(text: &str, into: &mut T) -> bool {
    text.trim().parse().map(|value| *into = value).is_ok()
}

pub const MEGABIT: f64 = 1_000_000.;

const FIELDS: [Field; 15] = [
    Field {
        id: "listen",
        label: "Listen on (ip:port)",
        get: |c| Some(c.listen.clone()),
        set: |c, t| {
            c.listen = t.to_owned();
            true
        },
    },
    Field {
        id: "domain",
        label: "Domain",
        get: |c| Some(c.domain.clone().unwrap_or_default()),
        set: |c, t| {
            c.domain = optional(t);
            true
        },
    },
    Field {
        id: "public-origins",
        label: "Addresses of your tunnel or proxy (commas between)",
        get: |c| Some(c.public_origins.join(", ")),
        set: |c, t| {
            let parts = t.split([',', ' ']).filter(|part| !part.is_empty());
            let origins: Vec<String> = parts.map(str::to_owned).collect();
            let usable = origins.iter().all(|origin| address::span(origin).is_ok());
            if usable {
                c.public_origins = origins;
            }
            usable
        },
    },
    Field {
        id: "proxy",
        label: "Proxy on another computer or container (its IP)",
        get: |c| Some(c.proxy.clone().unwrap_or_default()),
        set: |c, t| {
            c.proxy = optional(t);
            true
        },
    },
    Field {
        id: "contact-email",
        label: "Contact email for the certificate",
        get: |c| match &c.certificate {
            Some(Certificate::Automatic(automatic)) => {
                Some(automatic.contact_email.clone().unwrap_or_default())
            }
            _ => None,
        },
        set: |c, t| {
            let Some(Certificate::Automatic(automatic)) = &mut c.certificate else {
                return false;
            };
            automatic.contact_email = optional(t);
            true
        },
    },
    Field {
        id: "cert",
        label: "Certificate file",
        get: |c| match &c.certificate {
            Some(Certificate::Files(files)) => Some(files.cert.clone()),
            _ => None,
        },
        set: |c, t| {
            let Some(Certificate::Files(files)) = &mut c.certificate else {
                return false;
            };
            files.cert = t.to_owned();
            true
        },
    },
    Field {
        id: "key",
        label: "Private key file",
        get: |c| match &c.certificate {
            Some(Certificate::Files(files)) => Some(files.key.clone()),
            _ => None,
        },
        set: |c, t| {
            let Some(Certificate::Files(files)) = &mut c.certificate else {
                return false;
            };
            files.key = t.to_owned();
            true
        },
    },
    Field {
        id: "relay",
        label: "Relay",
        get: |c| Some(c.relay.clone().unwrap_or_default()),
        set: |c, t| {
            c.relay = optional(t);
            true
        },
    },
    Field {
        id: "call-port",
        label: "Call port",
        get: |c| Some(c.call_port.to_string()),
        set: |c, t| number(t, &mut c.call_port),
    },
    Field {
        id: "max-orgs",
        label: "Most orgs",
        get: |c| Some(c.max_orgs.to_string()),
        set: |c, t| number(t, &mut c.max_orgs),
    },
    Field {
        id: "bandwidth",
        label: "Bandwidth limit (Mbit/s, 0 is none)",
        get: |c| Some((c.bandwidth_bps as f64 / MEGABIT).to_string()),
        set: |c, t| {
            let megabits = t.trim().parse::<f64>().ok();
            megabits
                .filter(|megabits| megabits.is_finite() && *megabits >= 0.)
                .map(|megabits| c.bandwidth_bps = (megabits * MEGABIT).round() as u64)
                .is_some()
        },
    },
    Field {
        id: "keep-free",
        label: "Disk space to keep free (GB)",
        get: |c| Some((c.keep_disk_free / GIB as u64).to_string()),
        set: |c, t| {
            let free = t
                .trim()
                .parse::<u64>()
                .ok()
                .and_then(|gb| gb.checked_mul(GIB as u64));
            free.map(|free| c.keep_disk_free = free).is_some()
        },
    },
    Field {
        id: "backup-folder",
        label: "Backup folder",
        get: |c| Some(c.backup_folder.clone().unwrap_or_default()),
        set: |c, t| {
            c.backup_folder = optional(t);
            true
        },
    },
    Field {
        id: "backup-hours",
        label: "Back up every (hours, 0 is never)",
        get: |c| Some(c.backup_every_hours.to_string()),
        set: |c, t| number(t, &mut c.backup_every_hours),
    },
    Field {
        id: "backup-keep",
        label: "Backups to keep (deleted data stays in them until they are gone)",
        get: |c| Some(c.backup_keep.to_string()),
        set: |c, t| number(t, &mut c.backup_keep),
    },
];

/// An on-off server setting, and what to warn of at its present value.
struct Toggle {
    id: &'static str,
    label: &'static str,
    get: fn(&ServerConfig) -> bool,
    set: fn(&mut ServerConfig, bool),
    risk: fn(bool) -> Option<&'static str>,
    /// Acted on by the dashboard on the server's own computer, so only that one can set it.
    local: bool,
}

pub const KEEP_AWAKE: &str = if KEEPS_AWAKE {
    "Keep this computer awake while the server runs"
} else {
    "Keep this computer awake (has no effect on this system)"
};

const TOGGLES: [Toggle; 4] = [
    Toggle {
        id: "plain-http",
        label: "Let other computers use plain HTTP",
        get: |c| c.plain_http_for_others,
        set: |c, on| c.plain_http_for_others = on,
        risk: |on| on.then_some(PLAIN_HTTP_RISK),
        local: false,
    },
    Toggle {
        id: "backup-encrypted",
        label: "Encrypt backups",
        get: |c| c.backup_encrypted,
        set: |c, on| c.backup_encrypted = on,
        risk: |on| (!on).then_some(PLAIN_BACKUP_RISK),
        local: false,
    },
    Toggle {
        id: "keep-awake",
        label: KEEP_AWAKE,
        get: |c| c.keep_awake,
        set: |c, on| c.keep_awake = on,
        risk: |_| None,
        local: true,
    },
    Toggle {
        id: "start-at-login",
        label: "Start when I log in",
        get: |c| c.start_at_login,
        set: |c, on| c.start_at_login = on,
        risk: |_| None,
        local: true,
    },
];

impl Dashboard {
    /// Changes the settings being edited.
    fn edit(&mut self, change: impl FnOnce(&mut ServerConfig), cx: &mut Context<Self>) {
        if let Load::Ready(Data::Config(config)) = &mut self.load {
            change(config);
            cx.notify();
        }
    }

    pub(crate) fn server_settings(
        &self,
        config: &ServerConfig,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut body = vec![muted(format!("Data folder: {}", config.data_dir))];
        let variant =
            |certificate: &Option<Certificate>| certificate.as_ref().map(std::mem::discriminant);
        let kind = CERTIFICATES
            .iter()
            .position(|(_, make)| variant(&make()) == variant(&config.certificate));
        body.push(
            choice(
                Select::new("certificate", kind, CERTIFICATES.iter().map(|row| row.0))
                    .label("Certificate")
                    .on_change(cx.listener(|this, chosen: &Option<usize>, _, cx| {
                        if let Some((_, make)) = chosen.and_then(|at| CERTIFICATES.get(at)) {
                            this.edit(|config| config.certificate = make(), cx);
                        }
                    })),
            )
            .into_any_element(),
        );
        let mut invalid = false;
        for field in &FIELDS {
            let Some(value) = (field.get)(config) else {
                continue;
            };
            let draft = self.drafts.get(field.id);
            let bad = draft.is_some_and(|draft| !(field.set)(&mut config.clone(), draft));
            invalid |= bad;
            body.push(
                TextField::new(field.id, draft.cloned().unwrap_or_else(|| value.into()))
                    .label(field.label)
                    .error(bad.then(|| "This isn't a valid value.".into()))
                    .on_change(cx.listener(move |this, typed: &SharedString, _, cx| {
                        this.drafts.insert(field.id, typed.clone());
                        this.edit(
                            |config| {
                                (field.set)(config, typed);
                            },
                            cx,
                        );
                    }))
                    .into_any_element(),
            );
        }
        body.extend(WAYS_IN.map(muted));
        let access = ACCESS
            .iter()
            .position(|access| access.0 as i32 == config.dashboard_access);
        body.push(
            choice(
                Select::new(
                    "dashboard-access",
                    access,
                    ACCESS.iter().map(|access| access.1),
                )
                .label("Who may use the dashboard")
                .on_change(cx.listener(|this, chosen: &Option<usize>, _, cx| {
                    if let Some((access, _)) = chosen.and_then(|at| ACCESS.get(at)) {
                        this.edit(|config| config.dashboard_access = *access as i32, cx);
                    }
                })),
            )
            .into_any_element(),
        );
        if config.dashboard_access() == DashboardAccess::Network {
            body.push(text(NETWORK_RISK));
        }
        let child = matches!(
            &self.link,
            Link::Up {
                host: Host::Child { .. },
                ..
            }
        );
        for toggle in &TOGGLES {
            let on = (toggle.get)(config);
            body.push(
                Switch::new(toggle.id, on)
                    .label(toggle.label)
                    .disabled(toggle.local && !child)
                    .on_change(cx.listener(move |this, on: &bool, _, cx| {
                        this.edit(|config| (toggle.set)(config, *on), cx);
                    }))
                    .into_any_element(),
            );
            body.extend((toggle.risk)(on).map(text));
        }
        if !child {
            body.push(muted(
                "Keeping the computer awake and starting at login are set in the dashboard on the server's own computer.",
            ));
        }
        let level = LOG_LEVELS
            .iter()
            .position(|level| level.0 == config.log_level);
        body.push(
            choice(
                Select::new("log-level", level, LOG_LEVELS.iter().map(|level| level.1))
                    .label("Log detail")
                    .on_change(cx.listener(|this, chosen: &Option<usize>, _, cx| {
                        if let Some((level, _)) = chosen.and_then(|at| LOG_LEVELS.get(at)) {
                            this.edit(|config| config.log_level = (*level).to_owned(), cx);
                        }
                    })),
            )
            .into_any_element(),
        );
        body.push(muted("Changes take effect when the server next starts."));
        let save = config.clone();
        body.push(
            Button::new("save-config", "Save")
                .disabled(invalid)
                .on_click(cx.listener(move |this, _, _, cx| this.save_config(save.clone(), cx)))
                .into_any_element(),
        );
        if child {
            body.push(button("restart", "Restart the server", cx, |this, cx| {
                this.leave(Choice::Ask(Ending::Stop(Then::StartAgain)), cx);
            }));
        }
        body
    }
}
