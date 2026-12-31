//! What the window shows.

use std::sync::Arc;

use oniontato_admin_api::{
    Ack, AutomaticCertificate, CertificateFiles, ChannelRow, CreatedInvite, CreatedOrg,
    MemberChange, MemberRow, ModerationAction, NewChannel, NewInvite, NewOrg, OrgPatch, OrgSummary,
    PolicyValues, Role, ServerConfig, member_change, prost::Message, server_config::Certificate,
    status::Reach,
};
use oniontato_policy::{GIB, choices::LOG_LEVELS};
use oniontato_ui_kit::{
    choice, page_header, row, section_label,
    text::{bytes, date},
};
use parallax::{
    gpui::{ClipboardItem, ElementId},
    prelude::*,
    widgets::{
        ScrollView, Space, Spinner, Text,
        button::elastic::Variant,
        generic::{Button, Select, Switch, TextField},
    },
};
use parallax_system::{Alert, AlertButton, alert};
use reqwest::Method;

use crate::{
    api::{Answer, Api},
    dashboard::{Dashboard, Data, Job, Load, PAGES, Page},
    server::{Host, Link, LinkEvent, Then},
};

/// Width of the sidebar.
const SIDEBAR: f32 = 200.;

/// Lowest first.
const ROLES: [(Role, &str); 5] = [
    (Role::Guest, "Guest"),
    (Role::Member, "Member"),
    (Role::Moderator, "Moderator"),
    (Role::Admin, "Admin"),
    (Role::Owner, "Owner"),
];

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

/// A server setting typed as text. `get` answers None when the field doesn't apply; `set` false for a bad value.
struct Field {
    id: &'static str,
    label: &'static str,
    get: fn(&ServerConfig) -> Option<String>,
    set: fn(&mut ServerConfig, &str) -> bool,
}

fn optional(text: &str) -> Option<String> {
    Some(text.trim().to_owned()).filter(|text| !text.is_empty())
}

fn number<T: std::str::FromStr>(text: &str, into: &mut T) -> bool {
    text.trim().parse().map(|value| *into = value).is_ok()
}

const FIELDS: [Field; 12] = [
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

fn job(run: impl Fn(&Api) -> Answer<Option<String>> + Send + Sync + 'static) -> Job {
    Arc::new(run)
}

/// A change whose answer is only that it happened.
fn change(method: Method, path: String, body: impl Message + 'static) -> Job {
    job(move |api| {
        // Whatever the server answers, only that it did it matters.
        api.call::<Ack>(method.clone(), &path, Some(&body))?;
        Ok(None)
    })
}

fn text(content: impl Into<SharedString>) -> AnyElement {
    Text::body(content.into()).into_any_element()
}

fn muted(content: impl Into<SharedString>) -> AnyElement {
    Text::muted(content.into()).into_any_element()
}

/// A row of a list: what it is, then what can be done with it.
fn line(
    title: String,
    detail: String,
    actions: Vec<AnyElement>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(Space::Related.px(window, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(Text::body(title))
                .child(Text::caption(detail)),
        )
        .children(actions)
        .into_any_element()
}

fn button(
    id: impl Into<ElementId>,
    label: &'static str,
    cx: &mut Context<Dashboard>,
    then: impl Fn(&mut Dashboard, &mut Context<Dashboard>) + 'static,
) -> AnyElement {
    Button::new(id, label)
        .on_click(cx.listener(move |this, _, _, cx| then(this, cx)))
        .into_any_element()
}

/// The same, after the person said yes: for what can't be taken back.
fn confirmed(
    id: impl Into<ElementId>,
    label: &'static str,
    question: String,
    run: Job,
    cx: &mut Context<Dashboard>,
) -> AnyElement {
    let dashboard = cx.entity();
    Button::new(id, label)
        .variant(Variant::Ghost)
        .on_click(move |_, window, cx| {
            let answer = alert(
                window,
                cx,
                Alert::new(question.clone())
                    .message("This can't be undone.")
                    .button(AlertButton::cancel("Cancel"))
                    .button(AlertButton::destructive(label)),
            );
            let (dashboard, run) = (dashboard.clone(), run.clone());
            cx.spawn(async move |cx| {
                if let Ok(Some(1)) = answer.await {
                    dashboard.update(cx, |this, cx| this.act(run, cx));
                }
            })
            .detach();
        })
        .into_any_element()
}

impl Dashboard {
    fn draft(&self, id: &str) -> String {
        self.drafts
            .get(id)
            .map_or_else(String::new, |draft| draft.trim().to_owned())
    }

    fn picked(&self, id: &str) -> usize {
        self.picks.get(id).copied().unwrap_or(0)
    }

    fn field(&self, id: &'static str, label: &'static str, cx: &mut Context<Self>) -> AnyElement {
        TextField::new(id, self.drafts.get(id).cloned().unwrap_or_default())
            .label(label)
            .on_change(cx.listener(move |this, typed: &SharedString, _, cx| {
                this.drafts.insert(id, typed.clone());
                cx.notify();
            }))
            .into_any_element()
    }

    fn switch(&self, id: &'static str, label: &'static str, cx: &mut Context<Self>) -> AnyElement {
        Switch::new(id, self.picked(id) == 1)
            .label(label)
            .on_change(cx.listener(move |this, on: &bool, _, cx| {
                this.picks.insert(id, usize::from(*on));
                cx.notify();
            }))
            .into_any_element()
    }

    /// No server yet: run one here, or look after one elsewhere.
    fn setup(&self, problem: Option<&String>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut body: Vec<AnyElement> = problem
            .map(|problem| text(problem.clone()))
            .into_iter()
            .collect();
        body.extend([
            text("Run your Oniontato server on this computer. It stays on while this app runs."),
            button("run-here", "Run a server here", cx, Self::run_here),
            muted("Or manage a server that already runs. Its admin token comes from `oniontato-server admin-token`."),
            self.field("url", "Server address", cx),
            self.field("token", "Admin token", cx),
            button("attach", "Connect", cx, |this, cx| {
                let host = Host::Attached { url: this.draft("url"), token: this.draft("token") };
                this.drafts.clear();
                this.connect(host, cx);
            }),
        ]);
        body
    }

    fn overview(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Link::Up { host, seen } = &self.link else {
            return Vec::new();
        };
        let status = &seen.status;
        let reach = match &status.reach {
            Some(Reach::LocalOnly(_)) | None => "Only this computer and its network".to_owned(),
            Some(Reach::Connecting(_)) => "Connecting".to_owned(),
            Some(Reach::Online(_)) => "Online".to_owned(),
            Some(Reach::Problem(message)) => message.clone(),
        };
        let facts = [
            ("Reachable", reach),
            ("Addresses", status.addresses.join(", ")),
            ("Version", status.version.clone()),
            ("Running since", date(status.started_at)),
            ("Server key", status.server_key.clone()),
            ("Orgs", seen.orgs.len().to_string()),
            ("Devices online", status.online_devices.to_string()),
            ("Calls now", status.active_calls.to_string()),
            ("Storage used", bytes(status.storage_used)),
            ("Disk free", bytes(status.disk_free)),
        ];
        let local = matches!(host, Host::Child { .. });
        let none = seen.orgs.is_empty();
        let mut body: Vec<AnyElement> = facts
            .into_iter()
            .map(|(name, value)| line(name.to_owned(), value, Vec::new(), window, cx))
            .collect();
        if none {
            body.push(button(
                "first-org",
                "Create your first org",
                cx,
                |this, cx| this.go(Page::Orgs, cx),
            ));
        }
        let leave = if local {
            "Stop the server"
        } else {
            "Disconnect"
        };
        body.push(button("stop", leave, cx, |this, cx| {
            this.send(LinkEvent::Stop(Then::Nothing), cx)
        }));
        body
    }

    fn org_list(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut body = Vec::new();
        for OrgSummary {
            slug,
            name,
            members,
            online,
            channels,
            storage_used,
            ..
        } in self.orgs()
        {
            let detail = format!(
                "{slug} · {members} members, {online} online · {channels} channels · {}",
                bytes(*storage_used)
            );
            let chosen = slug.clone();
            let actions = vec![
                button(
                    SharedString::from(format!("open-{slug}")),
                    "Members",
                    cx,
                    move |this, cx| {
                        this.page = Page::Members;
                        this.choose_org(chosen.clone(), cx);
                    },
                ),
                confirmed(
                    SharedString::from(format!("delete-{slug}")),
                    "Delete",
                    format!("Delete the org {name} and everything in it?"),
                    change(Method::DELETE, format!("orgs/{slug}"), Ack {}),
                    cx,
                ),
            ];
            body.push(line(name.clone(), detail, actions, window, cx));
        }
        if let Some(org) = self.org() {
            let slug = org.slug.clone();
            body.extend([
                section_label(format!("Change {}", org.name), window, cx).into_any_element(),
                self.field("rename", "New name", cx),
                self.field("redescribe", "New description", cx),
                button("save-org", "Save", cx, move |this, cx| {
                    let patch = OrgPatch {
                        name: optional(&this.draft("rename")),
                        description: optional(&this.draft("redescribe")),
                    };
                    this.act(change(Method::PATCH, format!("orgs/{slug}"), patch), cx);
                }),
            ]);
        }
        body.extend([
            section_label("New org", window, cx).into_any_element(),
            self.field("slug", "Short name, permanent (a-z, 0-9, -)", cx),
            self.field("name", "Name", cx),
            self.field("description", "Description", cx),
            button(
                "create-org",
                "Create org and owner invite",
                cx,
                |this, cx| {
                    let new = NewOrg {
                        slug: this.draft("slug"),
                        name: this.draft("name"),
                        description: this.draft("description"),
                    };
                    let run = job(move |api| {
                        let made: CreatedOrg = api.call(Method::POST, "orgs", Some(&new))?;
                        Ok(made.owner_invite.map(|invite| invite.link))
                    });
                    this.act(run, cx);
                },
            ),
        ]);
        body
    }

    fn members(
        &self,
        org: &str,
        members: &[MemberRow],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut body = Vec::new();
        for member in members {
            let name = &member.username;
            let path = format!("orgs/{org}/members/{name}");
            let detail = format!(
                "@{name} · {} devices · {} · seen {}{}{}",
                member.devices,
                bytes(member.storage_used),
                date(member.last_seen_at),
                if member.online { " · online" } else { "" },
                if member.suspended {
                    " · suspended"
                } else {
                    ""
                },
            );
            let role_path = path.clone();
            let role = choice(
                Select::new(
                    SharedString::from(format!("role-{name}")),
                    ROLES.iter().position(|role| role.0 as i32 == member.role),
                    ROLES.iter().map(|role| role.1),
                )
                .on_change(cx.listener(
                    move |this, chosen: &Option<usize>, _, cx| {
                        if let Some((role, _)) = chosen.and_then(|at| ROLES.get(at)) {
                            let set = MemberChange {
                                change: Some(member_change::Change::SetRole(*role as i32)),
                            };
                            this.act(change(Method::POST, role_path.clone(), set), cx);
                        }
                    },
                )),
            )
            .into_any_element();
            let moderate = |action: ModerationAction| MemberChange {
                change: Some(member_change::Change::Moderate(action as i32)),
            };
            let (label, toggle) = match member.suspended {
                true => ("Restore", moderate(ModerationAction::Restore)),
                false => ("Suspend", moderate(ModerationAction::Suspend)),
            };
            let toggle = change(Method::POST, path.clone(), toggle);
            let actions = vec![
                role,
                button(
                    SharedString::from(format!("suspend-{name}")),
                    label,
                    cx,
                    move |this, cx| {
                        this.act(toggle.clone(), cx);
                    },
                ),
                confirmed(
                    SharedString::from(format!("kick-{name}")),
                    "Remove",
                    format!("Remove {name}?"),
                    change(Method::POST, path.clone(), moderate(ModerationAction::Kick)),
                    cx,
                ),
                confirmed(
                    SharedString::from(format!("ban-{name}")),
                    "Ban",
                    format!("Ban {name}?"),
                    change(Method::POST, path, moderate(ModerationAction::Ban)),
                    cx,
                ),
            ];
            body.push(line(
                member.display_name.clone(),
                detail,
                actions,
                window,
                cx,
            ));
        }
        body
    }

    fn invites(&self, org: &str, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let path = format!("orgs/{org}/invites");
        let roles = ["Org default"]
            .into_iter()
            .chain(ROLES.iter().map(|role| role.1));
        let mut body = vec![
            self.field("ttl", "Valid for (hours, empty for the org default)", cx),
            self.field("uses", "Uses (empty for the org default)", cx),
            choice(
                Select::new("invite-role", Some(self.picked("invite-role")), roles)
                    .label("Joins as")
                    .on_change(cx.listener(|this, chosen: &Option<usize>, _, cx| {
                        this.picks.insert("invite-role", chosen.unwrap_or(0));
                        cx.notify();
                    })),
            )
            .into_any_element(),
        ];
        let target = path.clone();
        body.push(button(
            "create-invite",
            "Create invite",
            cx,
            move |this, cx| {
                let typed = |id: &str| {
                    optional(&this.draft(id))
                        .map(|text| text.parse::<u32>())
                        .transpose()
                };
                let (Ok(ttl_hours), Ok(uses)) = (typed("ttl"), typed("uses")) else {
                    this.notice = Some("Hours and uses are whole numbers.".to_owned());
                    return cx.notify();
                };
                let role = this
                    .picked("invite-role")
                    .checked_sub(1)
                    .map(|at| ROLES[at].0 as i32);
                let new = NewInvite {
                    ttl_hours,
                    uses,
                    role,
                };
                let path = target.clone();
                let run = job(move |api| {
                    let made: CreatedInvite = api.call(Method::POST, &path, Some(&new))?;
                    Ok(Some(made.link))
                });
                this.act(run, cx);
            },
        ));
        if let Load::Ready(Data::Invites(invites)) = &self.load {
            body.push(section_label("Open invites", window, cx).into_any_element());
            for invite in invites {
                let role = ROLES
                    .iter()
                    .find(|role| role.0 as i32 == invite.role)
                    .map_or("nothing", |role| role.1);
                let detail = format!(
                    "{} uses left · expires {}",
                    invite.uses_left,
                    date(invite.expires_at)
                );
                let revoke = confirmed(
                    SharedString::from(format!("revoke-{}", invite.id)),
                    "Revoke",
                    "Revoke this invite?".to_owned(),
                    change(Method::DELETE, format!("{path}/{}", invite.id), Ack {}),
                    cx,
                );
                let title = format!("Joins as {role}, made by {}", invite.created_by);
                body.push(line(title, detail, vec![revoke], window, cx));
            }
        }
        body
    }

    fn channels(
        &self,
        org: &str,
        channels: &[ChannelRow],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let path = format!("orgs/{org}/channels");
        let mut body: Vec<AnyElement> = channels
            .iter()
            .map(|channel| {
                let marks = [
                    (channel.private, " · private"),
                    (channel.announcement, " · announcements"),
                ];
                let marks: String = marks
                    .iter()
                    .filter(|mark| mark.0)
                    .map(|mark| mark.1)
                    .collect();
                let detail = format!(
                    "{} · {} members{marks} · {}",
                    channel.topic,
                    channel.members,
                    oniontato_ui_kit::text::encryption_words(channel.server_readable),
                );
                line(channel.name.clone(), detail, Vec::new(), window, cx)
            })
            .collect();
        body.extend([
            section_label("New channel", window, cx).into_any_element(),
            self.field("channel", "Name", cx),
            self.field("topic", "Topic", cx),
            self.switch("private", "Private", cx),
            self.switch("announcement", "Only admins post", cx),
            self.switch(
                "readable",
                "Server-readable: the server can read its messages",
                cx,
            ),
            button("create-channel", "Create channel", cx, move |this, cx| {
                let new = NewChannel {
                    name: this.draft("channel"),
                    topic: this.draft("topic"),
                    private: this.picked("private") == 1,
                    announcement: this.picked("announcement") == 1,
                    server_readable: this.picked("readable") == 1,
                };
                this.act(change(Method::POST, path.clone(), new), cx);
            }),
        ]);
        body
    }

    fn server_settings(&self, config: &ServerConfig, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
                        let Load::Ready(Data::Config(config)) = &mut this.load else {
                            return;
                        };
                        if let Some((_, make)) = chosen.and_then(|at| CERTIFICATES.get(at)) {
                            config.certificate = make();
                            cx.notify();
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
                        if let Load::Ready(Data::Config(config)) = &mut this.load {
                            (field.set)(config, typed);
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        let level = LOG_LEVELS
            .iter()
            .position(|level| level.0 == config.log_level);
        body.push(
            choice(
                Select::new("log-level", level, LOG_LEVELS.iter().map(|level| level.1))
                    .label("Log detail")
                    .on_change(cx.listener(|this, chosen: &Option<usize>, _, cx| {
                        let Load::Ready(Data::Config(config)) = &mut this.load else {
                            return;
                        };
                        if let Some((level, _)) = chosen.and_then(|at| LOG_LEVELS.get(at)) {
                            config.log_level = (*level).to_owned();
                            cx.notify();
                        }
                    })),
            )
            .into_any_element(),
        );
        body.push(
            Switch::new("start-at-login", config.start_at_login)
                .label("Start when I log in")
                .on_change(cx.listener(|this, on: &bool, _, cx| {
                    if let Load::Ready(Data::Config(config)) = &mut this.load {
                        config.start_at_login = *on;
                        cx.notify();
                    }
                }))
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
        if matches!(
            &self.link,
            Link::Up {
                host: Host::Child { .. },
                ..
            }
        ) {
            body.push(button("restart", "Restart the server", cx, |this, cx| {
                this.send(LinkEvent::Stop(Then::StartAgain), cx);
            }));
        }
        body
    }

    fn body(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let data = match &self.load {
            Load::Loading => return vec![Spinner::new("loading").into_any_element()],
            Load::Failed(problem) => {
                return vec![
                    text(problem.clone()),
                    button("retry", "Try again", cx, Self::reload),
                ];
            }
            Load::Ready(data) => data,
        };
        let slug = self.org().map_or("", |org| &org.slug);
        let body = match data {
            Data::Live if self.page == Page::Orgs => self.org_list(window, cx),
            Data::Live => self.overview(window, cx),
            Data::Members(members) => self.members(slug, members, window, cx),
            Data::Invites(_) => return self.invites(slug, window, cx),
            Data::Channels(channels) => return self.channels(slug, channels, window, cx),
            Data::Config(config) => self.server_settings(config, cx),
            Data::Policy(_) => {
                let path = format!("orgs/{slug}/policy");
                let mut body: Vec<AnyElement> = self
                    .form
                    .iter()
                    .map(|form| form.clone().into_any_element())
                    .collect();
                // Not a `cx.listener`: the form reports into the dashboard, which mustn't be borrowed meanwhile.
                let (dashboard, form) = (cx.entity(), self.form.clone());
                body.push(
                    Button::new("save-policy", "Save changes")
                        .on_click(move |_, window, cx| {
                            // What is still being typed belongs to the save: a click need not leave its field.
                            if let Some(form) = &form {
                                form.update(cx, |form, cx| form.commit_all(window, cx));
                            }
                            dashboard.update(cx, |this, cx| {
                                if !this.changes.values.is_empty() {
                                    let changed = PolicyValues {
                                        settings: this.changes.to_wire(),
                                    };
                                    this.act(change(Method::PUT, path.clone(), changed), cx);
                                }
                            });
                        })
                        .into_any_element(),
                );
                body
            }
            Data::Audit(entries) => {
                let mut body: Vec<AnyElement> = entries
                    .iter()
                    .map(|entry| {
                        let detail = format!("{} · {}", entry.who, date(entry.at));
                        line(entry.what.clone(), detail, Vec::new(), window, cx)
                    })
                    .collect();
                if let Some(oldest) = entries.iter().map(|entry| entry.id).min() {
                    body.push(button("older", "Older", cx, move |this, cx| {
                        this.before = Some(oldest);
                        this.reload(cx);
                    }));
                }
                if self.before.is_some() {
                    body.push(button("newest", "Newest", cx, |this, cx| {
                        this.go(Page::Audit, cx)
                    }));
                }
                body
            }
            Data::Backups(backups) => {
                let mut body = vec![
                    muted(
                        "Backups are encrypted unless that is turned off. Keep the key, which `oniontato-server backup-key` prints, away from this computer.",
                    ),
                    button("back-up", "Back up now", cx, |this, cx| {
                        this.act(change(Method::POST, "backups".to_owned(), Ack {}), cx);
                    }),
                ];
                body.extend(backups.iter().map(|backup| {
                    let detail = format!("{} · {}", date(backup.at), bytes(backup.size));
                    line(backup.file.clone(), detail, Vec::new(), window, cx)
                }));
                body
            }
        };
        match body.is_empty() {
            true => vec![muted("Nothing here yet.")],
            false => body,
        }
    }

    fn sidebar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let orgs = self.orgs();
        let chosen = self
            .org()
            .and_then(|org| orgs.iter().position(|other| other.slug == org.slug));
        let picker = (!orgs.is_empty()).then(|| {
            let slugs: Vec<String> = orgs.iter().map(|org| org.slug.clone()).collect();
            let picked = slugs.clone();
            choice(
                Select::new(
                    // The list reads its options when first shown, so other orgs must be another list.
                    SharedString::from(format!("org-{}", slugs.join("-"))),
                    chosen,
                    orgs.iter().map(|org| SharedString::from(org.name.clone())),
                )
                .label("Org")
                .on_change(cx.listener(
                    move |this, chosen: &Option<usize>, _, cx| {
                        if let Some(slug) = chosen.and_then(|at| picked.get(at)) {
                            this.choose_org(slug.clone(), cx);
                        }
                    },
                )),
            )
        });
        let pages: Vec<_> = PAGES
            .iter()
            .map(|entry| {
                let page = entry.page;
                row(entry.title, page == self.page, window, cx)
                    .child(entry.title)
                    .on_click(cx.listener(move |this, _, _, cx| this.go(page, cx)))
            })
            .collect();
        div()
            .id("sidebar")
            .flex_none()
            .w(px(SIDEBAR))
            .h_full()
            .overflow_y_scroll()
            .p(Space::Tight.px(window, cx))
            .border_r_1()
            .border_color(cx.theme().colors.border)
            .children(picker)
            .children(pages)
            .into_any_element()
    }
}

impl Render for Dashboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, body) = match &self.link {
            Link::Off { problem } => ("Set up", self.setup(problem.as_ref(), cx)),
            Link::Connecting { problem, .. } => {
                let mut body = vec![Spinner::new("connecting").into_any_element()];
                body.extend(problem.clone().map(muted));
                body.push(button("cancel", "Cancel", cx, |this, cx| {
                    this.send(LinkEvent::Stop(Then::Nothing), cx)
                }));
                ("Connecting", body)
            }
            Link::Stopping { then, .. } => {
                let words = match then {
                    Then::Nothing => "The server is stopping…",
                    Then::StartAgain => "The server is restarting…",
                };
                let spinner = Spinner::new("stopping").into_any_element();
                ("Stopping", vec![spinner, muted(words)])
            }
            Link::Up { .. } => (PAGES[self.page as usize].title, self.body(window, cx)),
        };
        let mut top: Vec<AnyElement> = self.notice.clone().map(text).into_iter().collect();
        if let Some(invite) = &self.invite_link {
            let copy = invite.clone();
            top.extend([
                section_label(
                    "New invite link: copy it now, it isn't shown again",
                    window,
                    cx,
                )
                .into_any_element(),
                Text::mono(invite.clone()).into_any_element(),
                Button::new("copy-invite", "Copy link")
                    .on_click(move |_, _, cx| {
                        cx.write_clipboard(
                            parallax::gpui::ClipboardKind::Standard,
                            ClipboardItem::new_string(copy.clone()),
                        )
                    })
                    .into_any_element(),
            ]);
        }
        let sidebar = matches!(self.link, Link::Up { .. }).then(|| self.sidebar(window, cx));
        let content = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(page_header(title, window, cx))
            .child(
                ScrollView::new("page").flex_1().min_h_0().child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(Space::Related.px(window, cx))
                        .p(Space::Group.px(window, cx))
                        .children(top)
                        .children(body),
                ),
            );
        div()
            .size_full()
            .flex()
            .bg(cx.theme().colors.background)
            .text_color(cx.theme().colors.foreground)
            .children(sidebar)
            .child(content)
    }
}
