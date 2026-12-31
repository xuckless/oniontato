//! The dialogs that start a direct message, a group or a channel.

use oniontato_client_core::{
    AccountId, Id,
    action::OrgAction,
    state::{Account, ConversationKind},
};
use oniontato_policy::keys;
use oniontato_ui_kit::{avatar, note, row, text::READABLE_WARNING};
use parallax::{
    gpui::Role,
    prelude::*,
    widgets::{
        AvatarSize, Space, Text,
        button::elastic::Variant,
        dialog::Modals,
        generic::{Button, Checkbox, TextField},
    },
};

use super::send;
use crate::{shell::Gate, store};

/// A channel's switches, in the order of `Form::on`.
const SWITCHES: [&str; 3] = [
    "Private",
    "Announcements only",
    "Server-readable (not end-to-end encrypted)",
];
const PRIVATE: usize = 0;
const ANNOUNCEMENT: usize = 1;
const READABLE: usize = 2;

struct Form {
    account: AccountId,
    kind: ConversationKind,
    name: SharedString,
    topic: SharedString,
    on: [bool; 3],
    members: Vec<Id>,
}

pub fn open_create_dialog(
    account: AccountId,
    kind: ConversationKind,
    window: &mut Window,
    cx: &mut App,
) {
    let title = match kind {
        ConversationKind::Direct => "New message",
        ConversationKind::Group => "New group",
        ConversationKind::Channel => "New channel",
    };
    let form = cx.new(|cx| {
        store::observe(window, cx, |_, _, cx| cx.notify()).detach();
        Form {
            account,
            kind,
            name: "".into(),
            topic: "".into(),
            on: [false; 3],
            members: Vec::new(),
        }
    });
    let opened = Modals::open(window, cx, move |dialog, _, _| {
        let form = form.clone();
        dialog.title(title).content(move |_, _, _| form)
    });
    if let Err(error) = opened {
        log::error!("cannot open the dialog: {error}");
    }
}

fn close(window: &mut Window, cx: &mut App) {
    if let Err(error) = Modals::close(window, cx) {
        log::warn!("cannot close the dialog: {error}");
    }
}

impl Form {
    fn offered(account: &Account, switch: usize) -> bool {
        match switch {
            PRIVATE => account.policy.flag(keys::CHANNELS_PRIVATE_ALLOWED),
            READABLE => {
                account.policy.flag(keys::SECURITY_READABLE_CHANNELS)
                    && Gate::Setting(keys::SECURITY_WHO_MAY_CREATE_READABLE).allows(account)
            }
            _ => true,
        }
    }
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = store::state(cx);
        let Some(account) = super::account_in(&state, self.account) else {
            return Text::muted("You're no longer in this org.").into_any_element();
        };
        let (id, kind) = (self.account, self.kind);
        let channel = kind == ConversationKind::Channel;
        let group = kind == ConversationKind::Group;
        let direct = kind == ConversationKind::Direct;
        let picks = direct || group || self.on[PRIVATE];

        let field = |key: &'static str,
                     label: &'static str,
                     value: &SharedString,
                     set: fn(&mut Self) -> &mut SharedString| {
            TextField::new(key, value.clone())
                .label(label)
                .on_change(cx.listener(move |this, text: &SharedString, _, cx| {
                    *set(this) = text.clone();
                    cx.notify();
                }))
        };
        let name = (!direct).then(|| field("name", "Name", &self.name, |f| &mut f.name));
        let topic = channel.then(|| field("topic", "Topic", &self.topic, |f| &mut f.topic));
        let switches: Vec<_> = SWITCHES
            .into_iter()
            .enumerate()
            .filter(|(at, _)| channel && Self::offered(account, *at))
            .map(|(at, label)| {
                Checkbox::new(("switch", at), self.on[at])
                    .label(label)
                    .on_change(cx.listener(move |this, on: &bool, _, cx| {
                        this.on[at] = *on;
                        cx.notify();
                    }))
            })
            .collect();
        let people: Vec<_> = account
            .members
            .values()
            .filter(|m| picks && m.id != account.me && !m.suspended)
            .map(|m| {
                let user = m.id;
                let chosen = self.members.contains(&user);
                row(
                    SharedString::from(format!("pick-{:?}", user.0)),
                    chosen,
                    window,
                    cx,
                )
                .role(Role::Button)
                .aria_label(SharedString::from(m.display_name.clone()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if direct {
                        send(id, OrgAction::OpenDirect(user), cx);
                        return close(window, cx);
                    }
                    if chosen {
                        this.members.retain(|m| *m != user);
                    } else {
                        this.members.push(user);
                    }
                    cx.notify();
                }))
                .child(avatar(
                    &m.display_name,
                    m.avatar.as_ref(),
                    AvatarSize::Small,
                    Some(m.online),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(Text::body(m.display_name.clone())),
                )
                .children(chosen.then(|| Text::caption("Chosen")))
            })
            .collect();
        let nobody =
            (picks && people.is_empty()).then(|| Text::muted("There is nobody else here yet."));
        // The person making it counts too.
        let most = account.policy.number(keys::CHANNELS_MAX_GROUP_MEMBERS);
        let too_many = group && self.members.len() as i64 >= most;
        let create = (!direct).then(|| {
            let ready =
                !self.name.trim().is_empty() && !too_many && (!group || !self.members.is_empty());
            Button::new("create", "Create")
                .variant(Variant::Primary)
                .disabled(!ready)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let on = |at: usize| this.on[at];
                    let action = OrgAction::CreateConversation {
                        kind,
                        name: this.name.trim().to_owned(),
                        topic: this.topic.trim().to_owned(),
                        private: on(PRIVATE) || kind == ConversationKind::Group,
                        announcement: on(ANNOUNCEMENT),
                        server_readable: on(READABLE),
                        members: this.members.clone(),
                    };
                    send(id, action, cx);
                    close(window, cx);
                }))
        });
        div()
            .flex()
            .flex_col()
            .gap(Space::Related.px(window, cx))
            .children(name)
            .children(topic)
            .children(switches)
            .children(self.on[READABLE].then(|| note(READABLE_WARNING)))
            .child(
                div()
                    .id("people")
                    .max_h(rems(16.))
                    .overflow_y_scroll()
                    .children(people),
            )
            .children(nobody)
            .children(
                too_many.then(|| Text::muted(format!("A group holds at most {most} people."))),
            )
            .children(create)
            .into_any_element()
    }
}
