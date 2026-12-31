//! Who is here, with their role and how far their key is trusted; adding and removing.

use oniontato_client_core::{
    action::OrgAction,
    state::{Account, Conversation, Member, Membership, OrgPage, Role, Trust},
};
use oniontato_ui_kit::{avatar, row, section_label};
use parallax::{
    gpui::Role as A11yRole,
    prelude::*,
    widgets::{AvatarSize, Space, Text, button::elastic::Variant, generic::Button},
};

use super::{ConversationPane, Rights, send};
use crate::shell::pages::confirmed_button;

const WIDTH: f32 = 260.;

fn standing(member: &Member) -> String {
    let role = match member.role {
        Role::Owner => Some("Owner"),
        Role::Admin => Some("Admin"),
        Role::Moderator => Some("Moderator"),
        Role::Member => None,
        Role::Guest => Some("Guest"),
    };
    let trust = match member.trust {
        Trust::Unverified => None,
        Trust::Verified => Some("Verified"),
        Trust::KeyChanged => Some("Key changed"),
    };
    let suspended = member.suspended.then_some("Suspended");
    let blocked = member.blocked.then_some("Blocked");
    let handle = format!("@{}", member.username);
    [Some(handle.as_str()), role, trust, suspended, blocked]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

impl ConversationPane {
    pub(super) fn members(
        &self,
        account: &Account,
        conversation: &Conversation,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (id, c) = (account.id, conversation.id);
        let rights = Rights::of(conversation);
        let settings = self.settings(account, conversation, window, cx);
        let person = |member: &Member, change: Option<(&'static str, OrgAction)>| {
            let user = member.id;
            let change = change.map(|(label, action)| {
                Button::new(SharedString::from(format!("{label}-{:?}", user.0)), label)
                    .variant(Variant::Ghost)
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        send(id, action.clone(), cx);
                    })
            });
            row(
                SharedString::from(format!("p-{:?}", user.0)),
                false,
                window,
                cx,
            )
            .role(A11yRole::Button)
            .aria_label(SharedString::from(member.display_name.clone()))
            .on_click(move |_, _, cx| send(id, OrgAction::Open(OrgPage::Profile(user)), cx))
            .child(avatar(
                &member.display_name,
                member.avatar.as_ref(),
                AvatarSize::Small,
                Some(member.online),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .child(Text::body(member.display_name.clone())),
                    )
                    .child(div().truncate().child(Text::caption(standing(member)))),
            )
            .children(change)
        };
        let here: Vec<_> = conversation
            .members
            .iter()
            .filter_map(|user| account.members.get(user))
            .map(|member| {
                let may_remove = rights.remove && member.id != account.me;
                let remove = may_remove.then(|| {
                    (
                        "Remove",
                        OrgAction::ChangeMembers {
                            conversation: c,
                            add: vec![],
                            remove: vec![member.id],
                        },
                    )
                });
                person(member, remove)
            })
            .collect();
        let others: Vec<_> = account
            .members
            .values()
            .filter(|m| rights.add && !m.suspended && !conversation.members.contains(&m.id))
            .map(|member| {
                let add = OrgAction::ChangeMembers {
                    conversation: c,
                    add: vec![member.id],
                    remove: vec![],
                };
                person(member, Some(("Add", add)))
            })
            .collect();
        // A copy the server no longer has is deleted beside the writing field, and only here.
        let delete = (rights.delete && conversation.membership != Membership::Gone).then(|| {
            confirmed_button(
                "delete-conversation",
                "Delete conversation",
                format!("Delete {} for everyone?", conversation.title),
                id,
                OrgAction::DeleteConversation(c),
            )
            .variant(Variant::Ghost)
        });
        div()
            .id("member-panel")
            .h_full()
            .w(px(WIDTH))
            .flex_none()
            .overflow_y_scroll()
            .p(Space::Tight.px(window, cx))
            .border_l_1()
            .border_color(cx.theme().colors.border)
            .children(settings)
            .child(section_label(
                format!("Members ({})", here.len()),
                window,
                cx,
            ))
            .children(
                here.is_empty()
                    .then(|| Text::muted("The member list isn't here yet.")),
            )
            .children(here)
            .children((!others.is_empty()).then(|| section_label("Add people", window, cx)))
            .children(others)
            .children(delete)
    }
}
