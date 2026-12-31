//! Invites: make one, see the link once, revoke the old ones.

use oniontato_client_core::{AccountId, Action, action::OrgAction};
use oniontato_policy::keys;
use oniontato_ui_kit::{choice, empty_state, note, section_label, text::date};
use parallax::{
    gpui::ClipboardItem,
    prelude::*,
    widgets::{
        Space, Text,
        button::elastic::Variant,
        generic::{Button, Select},
    },
};

use super::{ROLES, account, action_button, confirmed_button, follow, my_role, page, role_name};
use crate::store;

/// `None` leaves it to the org.
const LIFETIMES: [(&str, Option<u32>); 5] = [
    ("Org default", None),
    ("1 hour", Some(1)),
    ("1 day", Some(24)),
    ("7 days", Some(168)),
    ("30 days", Some(720)),
];
const USES: [(&str, Option<u32>); 5] = [
    ("Org default", None),
    ("Once", Some(1)),
    ("5 times", Some(5)),
    ("25 times", Some(25)),
    ("100 times", Some(100)),
];

pub struct InvitesPage {
    account: AccountId,
    /// What is chosen in the three selects. For the role, 0 is the org's default and `n` is `ROLES[n - 1]`.
    lifetime: usize,
    uses: usize,
    role: usize,
    _state: Subscription,
}

impl InvitesPage {
    pub fn new(account: AccountId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            account,
            lifetime: 0,
            uses: 0,
            role: 0,
            _state: follow(window, cx),
        }
    }
}

impl Render for InvitesPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(account) = account(self.account, cx) else {
            return empty_state(
                "Invites",
                "This org is no longer on this device.",
                window,
                cx,
            )
            .into_any_element();
        };
        let id = account.id;
        let create = OrgAction::CreateInvite {
            ttl_hours: LIFETIMES[self.lifetime].1,
            uses: USES[self.uses].1,
            role: self.role.checked_sub(1).map(|at| ROLES[at].0),
        };
        // Nobody invites someone above their own rank, and ownership isn't handed out by link.
        let roles = ["Org default"]
            .into_iter()
            .chain(ROLES[..my_role(&account) as usize].iter().map(|r| r.1));
        let mut body = vec![
            choice(
                Select::new(
                    "lifetime",
                    Some(self.lifetime),
                    LIFETIMES.iter().map(|row| row.0),
                )
                .label("Expires after")
                .on_change(cx.listener(|this, chosen: &Option<usize>, _, cx| {
                    this.lifetime = chosen.unwrap_or(0);
                    cx.notify();
                })),
            )
            .into_any_element(),
            choice(
                Select::new("uses", Some(self.uses), USES.iter().map(|row| row.0))
                    .label("Can be used")
                    .on_change(cx.listener(|this, chosen: &Option<usize>, _, cx| {
                        this.uses = chosen.unwrap_or(0);
                        cx.notify();
                    })),
            )
            .into_any_element(),
            choice(
                Select::new("invite-role", Some(self.role), roles)
                    .label("Joins as")
                    .on_change(cx.listener(|this, chosen: &Option<usize>, _, cx| {
                        this.role = chosen.unwrap_or(0);
                        cx.notify();
                    })),
            )
            .into_any_element(),
            action_button("create-invite", "Create invite", id, create).into_any_element(),
        ];
        // Where the org takes people without an invite, a link that holds none is worth having.
        let without = match account.policy.text(keys::JOINING_MODE).as_str() {
            "approval" => Some("Whoever has it can ask to join; an admin decides."),
            "open" => Some("Whoever has it can join."),
            _ => None,
        };
        if let Some(who) = without {
            let share = "Make a link without an invite";
            body.extend([
                action_button("share-link", share, id, OrgAction::ShareLink)
                    .variant(Variant::Secondary)
                    .into_any_element(),
                note(who).into_any_element(),
            ]);
        }
        if let Some(link) = &account.new_invite_link {
            let copy = link.clone();
            body.extend([
                section_label("New link: copy it now, it isn't shown again", window, cx)
                    .into_any_element(),
                Text::mono(link.clone()).into_any_element(),
                Button::new("copy-invite", "Copy link")
                    .on_click(move |_, _, cx| {
                        cx.write_clipboard(
                            parallax::gpui::ClipboardKind::Standard,
                            ClipboardItem::new_string(copy.clone()),
                        )
                    })
                    .into_any_element(),
                Button::new("forget-invite", "Done")
                    .variant(Variant::Ghost)
                    .on_click(move |_, _, cx| {
                        store::send(Action::Org(id, OrgAction::ForgetInviteLink), cx)
                    })
                    .into_any_element(),
            ]);
        }
        body.push(section_label("Open invites", window, cx).into_any_element());
        if account.invites.is_empty() {
            body.push(Text::muted("None.").into_any_element());
        }
        body.extend(account.invites.iter().map(|invite| {
            let key = SharedString::from(format!("revoke-{:?}", invite.id.0));
            div()
                .flex()
                .items_center()
                .gap(Space::Related.px(window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Text::body(format!(
                            "{} · by {}",
                            role_name(invite.role),
                            invite.created_by
                        )))
                        .child(Text::caption(format!(
                            "Expires {} · {} uses left",
                            date(invite.expires_at),
                            invite.uses_left
                        ))),
                )
                .child(confirmed_button(
                    key,
                    "Revoke",
                    "Revoke this invite?".into(),
                    id,
                    OrgAction::RevokeInvite(invite.id),
                ))
                .into_any_element()
        }));
        page("Invites", body, window, cx)
    }
}
