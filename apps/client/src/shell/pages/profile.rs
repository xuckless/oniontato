//! One member: who they are, whether their key is theirs, and what may be done about them. Ours can be edited.

use oniontato_client_core::{
    AccountId, Action, Id,
    action::OrgAction,
    state::{Account, Member, Role, Trust},
};
use oniontato_policy::keys;
use oniontato_ui_kit::{
    avatar, choice, empty_state, note, section_label,
    text::KIT_RESTORE,
    text::{BLOCK, safety_lines},
};
use parallax::{
    prelude::*,
    widgets::{
        AvatarSize, Heading, Space, Text,
        button::elastic::Variant,
        generic::{Button, Select, TextField},
    },
};

use super::{
    ROLES, account, action_button, confirmed_button, explained_button, follow, my_role, page,
    pick_picture, standing,
};
use crate::store;

/// The org's own roles, to give one or take it away, where the org has them.
fn custom_role_choice(account: &Account, member: &Member) -> Option<AnyElement> {
    if !account.policy.flag(keys::CHANNELS_CUSTOM_ROLES) || account.custom_roles.is_empty() {
        return None;
    }
    let (id, who, plain) = (account.id, member.id, member.role);
    let roles: Vec<Id> = account.custom_roles.iter().map(|role| role.id).collect();
    let held = member
        .custom_role
        .and_then(|held| roles.iter().position(|role| *role == held))
        .map_or(0, |at| at + 1);
    let names = ["None".to_owned()]
        .into_iter()
        .chain(account.custom_roles.iter().map(|role| role.name.clone()));
    Some(
        choice(
            // The list reads its options when first shown, so other roles must be another list.
            Select::new(
                SharedString::from(format!("custom-{:?}-{}", who.0, roles.len())),
                Some(held),
                names.map(SharedString::from),
            )
            .label("Custom role")
            .on_change(move |chosen, _, cx| {
                let Some(at) = *chosen else { return };
                let action = match at.checked_sub(1).and_then(|at| roles.get(at)) {
                    Some(&role) => OrgAction::SetCustomRole { member: who, role },
                    // Naming the role they have on its own takes the other one away.
                    None => OrgAction::SetRole {
                        member: who,
                        role: plain,
                    },
                };
                store::send(Action::Org(id, action), cx);
            }),
        )
        .into_any_element(),
    )
}

pub struct ProfilePage {
    account: AccountId,
    member: Id,
    /// What is typed as our new name; `None` until it is edited.
    name: Option<SharedString>,
    /// Why the chosen picture couldn't be read.
    problem: Option<String>,
    _state: Subscription,
}

impl ProfilePage {
    pub fn new(
        account: AccountId,
        member: Id,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            account,
            member,
            name: None,
            problem: None,
            _state: follow(window, cx),
        }
    }
}

impl Render for ProfilePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let account = account(self.account, cx);
        let Some((account, member)) = account
            .as_ref()
            .and_then(|a| Some((a, a.members.get(&self.member)?)))
        else {
            return empty_state("Profile", "This person isn't known here.", window, cx)
                .into_any_element();
        };
        let mut body = vec![
            avatar(
                &member.display_name,
                member.avatar.as_ref(),
                AvatarSize::Large,
                Some(member.online),
            )
            .into_any_element(),
            Heading::h3(member.display_name.clone()).into_any_element(),
            note(format!(
                "@{} · {}",
                member.username,
                standing(account, member)
            ))
            .into_any_element(),
        ];
        body.extend(
            member
                .suspended
                .then(|| Text::muted("Suspended").into_any_element()),
        );
        if member.id == account.me {
            let account = self.account;
            let name = self
                .name
                .clone()
                .unwrap_or_else(|| member.display_name.clone().into());
            let changed = !name.trim().is_empty() && name.as_ref() != member.display_name;
            let save = Action::Org(
                account,
                OrgAction::UpdateProfile {
                    display_name: Some(name.trim().to_owned()),
                    avatar: None,
                },
            );
            body.extend([
                section_label("Your profile", window, cx).into_any_element(),
                TextField::new("display-name", name)
                    .label("Display name")
                    .on_change(cx.listener(|this, text: &SharedString, _, cx| {
                        this.name = Some(text.clone());
                        cx.notify();
                    }))
                    .into_any_element(),
                Button::new("save-name", "Save name")
                    .disabled(!changed)
                    .on_click(move |_, _, cx| store::send(save.clone(), cx))
                    .into_any_element(),
                Button::new("picture", "Change picture")
                    .variant(Variant::Secondary)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let account = this.account;
                        let picked = pick_picture(window, cx);
                        cx.spawn(async move |this, cx| {
                            let result = picked.await;
                            this.update(cx, |this, cx| {
                                this.problem = None;
                                match result {
                                    Ok(Some(avatar)) => store::send(
                                        Action::Org(
                                            account,
                                            OrgAction::UpdateProfile {
                                                display_name: None,
                                                avatar: Some(avatar),
                                            },
                                        ),
                                        cx,
                                    ),
                                    Ok(None) => {}
                                    Err(error) => this.problem = Some(error.to_string()),
                                }
                                cx.notify();
                            })
                        })
                        .detach_and_log_err(cx);
                    }))
                    .into_any_element(),
            ]);
        } else {
            let (id, who) = (account.id, member.id);
            let mine = my_role(account);
            let verified = member.trust == Trust::Verified;
            body.extend([
                action_button("message", "Message", id, OrgAction::OpenDirect(who)).into_any_element(),
                section_label("Safety number", window, cx).into_any_element(),
                Text::muted(match member.trust {
                    Trust::Unverified => "Compare these digits with theirs in person or on a call.",
                    Trust::Verified => "You verified this person.",
                    Trust::KeyChanged => "Their key is not the one you knew. Compare the number again before trusting it.",
                })
                .into_any_element(),
            ]);
            match &member.safety_number {
                Some(number) => {
                    body.extend(
                        safety_lines(number)
                            .into_iter()
                            .map(|line| Text::mono(line).into_any_element()),
                    );
                    let label = if verified {
                        "Remove verification"
                    } else {
                        "Mark as verified"
                    };
                    let action = OrgAction::SetVerified {
                        member: who,
                        verified: !verified,
                    };
                    body.push(
                        action_button("verify", label, id, action)
                            .variant(Variant::Secondary)
                            .into_any_element(),
                    );
                }
                None => body.push(Text::muted("Not available yet.").into_any_element()),
            }
            let block = OrgAction::Block {
                member: who,
                blocked: !member.blocked,
            };
            body.push(match member.blocked {
                true => action_button("unblock", "Unblock", id, block)
                    .variant(Variant::Secondary)
                    .into_any_element(),
                false => explained_button(
                    "block",
                    "Block",
                    format!("Block {}?", member.display_name),
                    BLOCK,
                    id,
                    block,
                )
                .variant(Variant::Secondary)
                .into_any_element(),
            });
            if mine >= Role::Moderator && mine > member.role {
                body.push(section_label("Moderation", window, cx).into_any_element());
                if mine >= Role::Admin {
                    let roles = ROLES[..mine as usize].iter().map(|(_, name)| *name);
                    body.push(
                        choice(
                            Select::new(
                                SharedString::from(format!("role-{:?}", who.0)),
                                Some(member.role as usize),
                                roles,
                            )
                            .label("Role")
                            .on_change(move |chosen, _, cx| {
                                if let Some((role, _)) = chosen.and_then(|at| ROLES.get(at)) {
                                    store::send(
                                        Action::Org(
                                            id,
                                            OrgAction::SetRole {
                                                member: who,
                                                role: *role,
                                            },
                                        ),
                                        cx,
                                    );
                                }
                            }),
                        )
                        .into_any_element(),
                    );
                    body.extend(custom_role_choice(account, member));
                }
                let suspend = OrgAction::Suspend {
                    member: who,
                    suspended: !member.suspended,
                };
                let label = if member.suspended {
                    "Restore"
                } else {
                    "Suspend"
                };
                let name = &member.display_name;
                if member.kit_used {
                    body.push(note(KIT_RESTORE).into_any_element());
                }
                body.push(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(Space::Related.px(window, cx))
                        .child(
                            action_button("suspend", label, id, suspend)
                                .variant(Variant::Secondary),
                        )
                        .child(confirmed_button(
                            "kick",
                            "Remove",
                            format!("Remove {name}?"),
                            id,
                            OrgAction::Kick(who),
                        ))
                        .child(confirmed_button(
                            "ban",
                            "Ban",
                            format!("Ban {name}?"),
                            id,
                            OrgAction::Ban(who),
                        ))
                        .into_any_element(),
                );
            }
        }
        body.extend(
            self.problem
                .clone()
                .map(|problem| Text::body(problem).into_any_element()),
        );
        page("Profile", body, window, cx)
    }
}
