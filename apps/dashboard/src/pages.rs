//! What the window shows.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use oniontato_admin_api::{
    Ack, ApiError, BackupKey, BackupRow, ChannelRow, CreatedInvite, CreatedOrg, Live, MemberChange,
    MemberRow, ModerationAction, NewChannel, NewInvite, NewOrg, OrgPatch, OrgSummary, PolicyValues,
    Role, ServerConfig, member_change, prost::Message, status::Reach,
};
use oniontato_policy::SETTINGS;
use oniontato_ui_kit::{
    choice, note, page_header, row, section_label,
    text::{bytes, date},
};
use parallax::{
    TestTextExt as _,
    gpui::{ClipboardItem, ElementId, accesskit::Role as A11yRole},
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
    api::Api,
    dashboard::{Dashboard, Data, Job, Load, PAGES, Page, Shown},
    leave::{Choice, Ending, Leave},
    letin::router_says,
    live::speed,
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

pub(crate) fn optional(text: &str) -> Option<String> {
    Some(text.trim().to_owned()).filter(|text| !text.is_empty())
}

fn job(run: impl Fn(&Api) -> Result<Shown, ApiError> + Send + Sync + 'static) -> Job {
    Arc::new(run)
}

/// A change whose answer is only that it happened.
fn change(method: Method, path: String, body: impl Message + 'static) -> Job {
    job(move |api| {
        // Whatever the server answers, only that it did it matters.
        api.call::<Ack>(method.clone(), &path, Some(&body))?;
        Ok(Shown::Nothing)
    })
}

/// A line of text that tests can read back.
pub(crate) fn words(text: Text, content: impl Into<SharedString>) -> AnyElement {
    text.test_text(content.into()).into_any_element()
}

pub(crate) fn text(content: impl Into<SharedString>) -> AnyElement {
    let content = content.into();
    words(Text::body(content.clone()), content)
}

pub(crate) fn muted(content: impl Into<SharedString>) -> AnyElement {
    note(content).into_any_element()
}

/// Puts `copied` on the clipboard.
pub(crate) fn copy(id: impl Into<ElementId>, label: &'static str, copied: String) -> AnyElement {
    Button::new(id, label)
        .on_click(move |_, _, cx| {
            cx.write_clipboard(
                parallax::gpui::ClipboardKind::Standard,
                ClipboardItem::new_string(copied.clone()),
            )
        })
        .into_any_element()
}

/// Text to be copied exactly.
pub(crate) fn mono(content: String) -> AnyElement {
    words(Text::mono(content.clone()), content)
}

/// A path as it is typed into a shell.
fn quoted(path: &std::path::Path) -> String {
    format!("\"{}\"", path.display())
}

/// The invite just made, which isn't shown again.
fn new_invite(
    org: &str,
    made: &CreatedInvite,
    new: NewInvite,
    cx: &mut Context<Dashboard>,
) -> Vec<AnyElement> {
    let mut shown = vec![
        text("New invite link: copy it now, it isn't shown again"),
        mono(made.link.clone()),
    ];
    shown.extend(made.warning.clone().map(text));
    shown.push(copy("copy-invite", "Copy link", made.link.clone()));
    let path = format!("orgs/{org}/invites");
    let old = made.invite.as_ref().map(|invite| invite.id.clone());
    let org = org.to_owned();
    let again = job(move |api| {
        let made: CreatedInvite = api.call(Method::POST, &path, Some(&new))?;
        // The link it replaces stops working, once there is another.
        if let Some(old) = &old {
            api.call::<Ack>(Method::DELETE, &format!("{path}/{old}"), Some(&Ack {}))?;
        }
        let org = org.clone();
        Ok(Shown::Invite { org, made, new })
    });
    shown.push(button(
        "new-invite",
        "Make a new invite in its place",
        cx,
        move |this, cx| this.act(again.clone(), cx),
    ));
    shown
}

/// A row of a list: what it is, then what can be done with it.
pub(crate) fn line(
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
                .child(words(Text::body(title.clone()), title))
                .child(words(Text::caption(detail.clone()), detail)),
        )
        .children(actions)
        .into_any_element()
}

pub(crate) fn button(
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
    pub(crate) fn draft(&self, id: &str) -> String {
        self.drafts
            .get(id)
            .map_or_else(String::new, |draft| draft.trim().to_owned())
    }

    pub(crate) fn picked(&self, id: &str) -> usize {
        self.picks.get(id).copied().unwrap_or(0)
    }

    pub(crate) fn field(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
        // A computer that never had a server gets the whole of it in one go.
        let fresh = self.never_set_up();
        if fresh {
            body.extend(self.let_in_form(cx));
            body.push(muted("Or set it up by hand."));
        }
        body.extend([
            text("Run your Oniontato server on this computer. It stays on while this app runs."),
            button("run-here", "Run a server here", cx, Self::run_here),
            muted("Or manage a server that already runs. Its admin token comes from `oniontato-server admin-token`."),
            muted("From another computer, that server needs a certificate, and its owner has to open its dashboard to the network in Server settings."),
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

    fn overview(&self, live: &Live, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Link::Up { host, seen } = &self.link else {
            return Vec::new();
        };
        let status = &seen.status;
        let router = status.router.as_ref().and_then(router_says);
        let reach = match &status.reach {
            // An open port nothing has checked: said as it is.
            Some(Reach::LocalOnly(_)) if router.as_ref().is_some_and(|r| !r.1.is_empty()) => {
                router.map(|(words, _)| words).unwrap_or_default()
            }
            Some(Reach::LocalOnly(_)) | None => {
                "No address for others: invites work only on this computer".to_owned()
            }
            Some(Reach::Connecting(_)) => "Connecting".to_owned(),
            Some(Reach::Online(_)) if !status.led_here.is_empty() => {
                "Online. Tested from this computer.".to_owned()
            }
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
            ("Upload now", speed(live.now.unwrap_or_default().up)),
            ("Download now", speed(live.now.unwrap_or_default().down)),
            ("Calls now", status.active_calls.to_string()),
            ("Storage used", bytes(status.storage_used)),
            ("Disk free", bytes(status.disk_free)),
        ];
        let local = matches!(host, Host::Child { .. });
        let none = seen.orgs.is_empty();
        let mut body = Vec::new();
        if let Host::Child { crashes, .. } = host
            && !crashes.last.is_empty()
        {
            body.push(text(format!(
                "The server stopped unexpectedly and was started again. Last time: {}",
                crashes.last
            )));
        }
        body.extend(self.health_summary(cx));
        body.extend(self.way_in(cx));
        body.extend(
            facts
                .into_iter()
                .map(|(name, value)| line(name.to_owned(), value, Vec::new(), window, cx)),
        );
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
        body.push(button("stop", leave, cx, move |this, cx| {
            // Disconnecting from a server elsewhere stops nothing.
            match local {
                true => this.leave(Choice::Ask(Ending::Stop(Then::Nothing)), cx),
                false => this.send(LinkEvent::Stop(Then::Nothing), cx),
            }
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
                        let owner = NewInvite {
                            ttl_hours: None,
                            uses: Some(1),
                            role: Some(Role::Owner as i32),
                        };
                        Ok(made
                            .owner_invite
                            .map_or(Shown::Nothing, |made| Shown::Invite {
                                org: new.slug.clone(),
                                made,
                                new: owner,
                            }))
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
        let (target, slug) = (path.clone(), org.to_owned());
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
                    return this.problem("Hours and uses are whole numbers.", cx);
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
                let (path, org) = (target.clone(), slug.clone());
                let run = job(move |api| {
                    let made: CreatedInvite = api.call(Method::POST, &path, Some(&new))?;
                    let org = org.clone();
                    Ok(Shown::Invite { org, made, new })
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

    fn backups(
        &self,
        backups: &[BackupRow],
        config: &ServerConfig,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut body = vec![muted(
            "A backup can't be opened without the backup key. Keep a copy of the key somewhere other than this computer.",
        )];
        if !config.backup_encrypted {
            body.push(text(
                "Encryption is turned off in Server settings: new backups are not encrypted.",
            ));
        }
        body.push(button("back-up", "Back up now", cx, |this, cx| {
            this.act(change(Method::POST, "backups".to_owned(), Ack {}), cx);
        }));
        match &self.shown {
            Shown::BackupKey(key) => body.extend([
                mono(key.clone()),
                copy("copy-key", "Copy key", key.clone()),
                button("hide-key", "Hide the key", cx, |this, cx| {
                    this.shown = Shown::Nothing;
                    cx.notify();
                }),
            ]),
            _ => body.push(button("show-key", "Show the backup key", cx, |this, cx| {
                let run = job(|api| {
                    let key: BackupKey = api.call(Method::GET, "backup-key", None::<&Ack>)?;
                    Ok(Shown::BackupKey(key.key))
                });
                this.act(run, cx);
            })),
        }
        // The server this dashboard runs is started from its own folder, so that is where it is restored to.
        let (program, into) = match &self.link {
            Link::Up {
                host: Host::Child { here, .. },
                ..
            } => (quoted(&here.program), quoted(&here.data)),
            _ => ("oniontato-server".to_owned(), "restored-data".to_owned()),
        };
        let folder = config.backup_folder.as_ref().map_or_else(
            || Path::new(&config.data_dir).join("backups"),
            PathBuf::from,
        );
        body.extend([
            muted("To restore: save the key in a file named backup.key, stop the server, and run the command below a backup on the server's computer, from the folder that holds backup.key."),
            muted(format!("It restores into an empty folder, {into}: move what is there away first.")),
            muted("With a key given, a file that isn't encrypted with it is refused, so a swapped one is not restored. For a backup made with encryption off, leave --key out."),
        ]);
        for backup in backups {
            let detail = format!("{} · {}", date(backup.at), bytes(backup.size));
            let command = format!(
                "{program} restore {} --key backup.key --data-dir {into}",
                quoted(&folder.join(&backup.file))
            );
            body.extend([
                line(backup.file.clone(), detail, Vec::new(), window, cx),
                mono(command.clone()),
                copy(
                    SharedString::from(format!("copy-{}", backup.file)),
                    "Copy command",
                    command,
                ),
            ]);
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
            Data::Link => self.org_list(window, cx),
            Data::Numbers(live) if self.page == Page::Overview => self.overview(live, window, cx),
            Data::Numbers(live) => self.live(live, window, cx),
            Data::Checks(checks) => self.health(checks, window, cx),
            Data::Logs(logs) => self.logs(logs, cx),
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
            Data::Backups(backups, config) => self.backups(backups, config, window, cx),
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
                    .role(A11yRole::Button)
                    .aria_label(entry.title)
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
            link if !self.letin.idle() && !matches!(link, Link::Stopping { .. }) => {
                ("Letting people in", self.letting_in(cx))
            }
            Link::Off { problem } => ("Set up", self.setup(problem.as_ref(), cx)),
            Link::Connecting { problem, .. } => {
                let mut body = vec![Spinner::new("connecting").into_any_element()];
                body.extend(problem.clone().map(muted));
                body.push(button("cancel", "Cancel", cx, |this, cx| {
                    this.send(LinkEvent::Stop(Then::Nothing), cx)
                }));
                ("Connecting", body)
            }
            Link::Crashed { crashes, .. } => {
                let body = vec![
                    Spinner::new("crashed").into_any_element(),
                    text("The server stopped unexpectedly. Starting it again…"),
                    muted(crashes.last.clone()),
                    button("stay-off", "Leave it off", cx, |this, cx| {
                        this.send(LinkEvent::Stop(Then::Nothing), cx)
                    }),
                ];
                ("Restarting", body)
            }
            Link::Stopping { then, .. } => {
                let words = match then {
                    Then::Nothing => "The server is stopping…",
                    Then::StartAgain => "The server is restarting…",
                };
                let spinner = Spinner::new("stopping").into_any_element();
                ("Stopping", vec![spinner, muted(words)])
            }
            Link::Up { .. } => match self.leaving {
                Leave::Asking(ending) => ("Stopping", self.question(ending, cx)),
                Leave::Stay | Leave::WhenDone(_) => {
                    (PAGES[self.page as usize].title, self.body(window, cx))
                }
            },
        };
        let mut top: Vec<AnyElement> = self.waiting(cx);
        if let Some(refused) = &self.notice {
            let setting = SETTINGS
                .iter()
                .find(|setting| Some(setting.key) == refused.field.as_deref());
            top.push(text(match setting {
                Some(setting) => format!("{}: {}", setting.label, refused.message),
                None => refused.message.clone(),
            }));
        }
        match &self.shown {
            Shown::Invite { org, made, new } => top.extend(new_invite(org, made, *new, cx)),
            Shown::LetIn(invites) => top.extend(invites.view()),
            Shown::Nothing | Shown::BackupKey(_) => {}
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
