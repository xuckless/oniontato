//! The org's policy, for admins: the form the dashboard also shows.

use std::sync::Arc;

use oniontato_client_core::{
    AccountId, Action, Id,
    action::{OrgAction, Picture},
    state::{Account, Role},
};
use oniontato_policy::{GRANTS, Policy, SETTINGS, keys};
use oniontato_ui_kit::{choice, empty_state, note, policy_form::PolicyForm, section_label};
use parallax::{
    prelude::*,
    widgets::{
        Space,
        button::elastic::Variant,
        generic::{Button, Select, Switch, TextField},
    },
};

use super::{ROLES, account, confirmed_button, follow, my_role, page, pick_picture, role_name};
use crate::store;

/// A custom role as it is being written.
#[derive(Clone)]
struct Draft {
    /// None: a new one.
    role: Option<Id>,
    name: SharedString,
    base: Role,
    grants: Vec<String>,
}

/// The org's icon and banner.
fn pictures(account: &Account, window: &Window, cx: &App) -> Vec<AnyElement> {
    let id = account.id;
    let rows = [
        (
            Picture::Icon,
            "Choose icon",
            "Remove icon",
            &account.org_icon,
        ),
        (
            Picture::Banner,
            "Choose banner",
            "Remove banner",
            &account.org_banner,
        ),
    ];
    let buttons = rows
        .into_iter()
        .flat_map(|(picture, choose, remove, held)| {
            let set = move |image| Action::Org(id, OrgAction::SetOrgPicture { picture, image });
            let chosen = Button::new(choose, choose)
                .variant(Variant::Secondary)
                .on_click(move |_, window, cx| {
                    let picked = pick_picture(window, cx);
                    cx.spawn(async move |cx| match picked.await {
                        Ok(Some(image)) => cx.update(|cx| store::send(set(image), cx)),
                        Ok(None) => {}
                        Err(error) => log::warn!("cannot read the picture: {error}"),
                    })
                    .detach();
                })
                .into_any_element();
            // An empty image takes the picture away.
            let removed = held.is_some().then(|| {
                Button::new(remove, remove)
                    .variant(Variant::Ghost)
                    .on_click(move |_, _, cx| store::send(set(Vec::new()), cx))
                    .into_any_element()
            });
            [Some(chosen), removed].into_iter().flatten()
        });
    vec![
        section_label("Pictures", window, cx).into_any_element(),
        div()
            .flex()
            .flex_wrap()
            .gap(Space::Tight.px(window, cx))
            .children(buttons)
            .into_any_element(),
    ]
}

pub struct OrgSettingsPage {
    account: AccountId,
    /// The form, the last values the org sent it, and the newest problem there was then.
    form: Option<(Arc<Policy>, u64, Entity<PolicyForm>)>,
    /// The custom role being written, if one is.
    draft: Option<Draft>,
    _state: Subscription,
}

impl OrgSettingsPage {
    pub fn new(account: AccountId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Going to another page drops this one with its fields, so no field hears that it was left.
        cx.on_release_in(window, |page, window, cx| {
            if let Some((.., form)) = &page.form {
                form.update(cx, |form, cx| form.commit_all(window, cx));
            }
        })
        .detach();
        Self {
            account,
            form: None,
            draft: None,
            _state: follow(window, cx),
        }
    }
}

impl OrgSettingsPage {
    fn edit(&mut self, change: impl FnOnce(&mut Draft), cx: &mut Context<Self>) {
        if let Some(draft) = &mut self.draft {
            change(draft);
            cx.notify();
        }
    }

    /// The org's own roles, which its owner writes.
    fn roles(&self, account: &Account, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if my_role(account) < Role::Owner || !account.policy.flag(keys::CHANNELS_CUSTOM_ROLES) {
            return Vec::new();
        }
        let id = account.id;
        let mut body = vec![section_label("Custom roles", window, cx).into_any_element()];
        for role in &account.custom_roles {
            let written = Draft {
                role: Some(role.id),
                name: role.name.clone().into(),
                base: role.base,
                grants: role.grants.clone(),
            };
            body.push(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(Space::Related.px(window, cx))
                    .child(div().flex_1().min_w_0().child(note(format!(
                        "{} · ranks as {}",
                        role.name,
                        role_name(role.base)
                    ))))
                    .child(
                        Button::new(
                            SharedString::from(format!("edit-{:?}", role.id.0)),
                            "Edit role",
                        )
                        .variant(Variant::Secondary)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.draft = Some(written.clone());
                            cx.notify();
                        })),
                    )
                    .child(confirmed_button(
                        SharedString::from(format!("delete-{:?}", role.id.0)),
                        "Delete role",
                        format!("Delete the role {}?", role.name),
                        id,
                        OrgAction::DeleteCustomRole(role.id),
                    ))
                    .into_any_element(),
            );
        }
        let Some(draft) = &self.draft else {
            body.push(
                Button::new("new-role", "New role")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.draft = Some(Draft {
                            role: None,
                            name: SharedString::default(),
                            base: Role::Member,
                            grants: Vec::new(),
                        });
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            return body;
        };
        // Ownership is not a custom role's to have.
        let bases = &ROLES[..Role::Owner as usize];
        body.push(
            TextField::new("role-name", draft.name.clone())
                .label("Role name")
                .on_change(cx.listener(|this, text: &SharedString, _, cx| {
                    this.edit(|draft| draft.name = text.clone(), cx);
                }))
                .into_any_element(),
        );
        body.push(
            choice(
                Select::new(
                    "role-base",
                    Some(draft.base as usize),
                    bases.iter().map(|role| role.1),
                )
                .label("Ranks as")
                .on_change(cx.listener(
                    move |this, chosen: &Option<usize>, _, cx| {
                        if let Some((base, _)) = chosen.and_then(|at| bases.get(at)) {
                            this.edit(|draft| draft.base = *base, cx);
                        }
                    },
                )),
            )
            .into_any_element(),
        );
        let grants = GRANTS.into_iter().filter_map(|key| {
            let setting = SETTINGS.iter().find(|setting| setting.key == key)?;
            let held = draft.grants.iter().any(|grant| grant == key);
            Some(
                Switch::new(key, held)
                    .label(format!("Also let through: {}", setting.label))
                    .on_change(cx.listener(move |this, on: &bool, _, cx| {
                        this.edit(
                            |draft| {
                                draft.grants.retain(|grant| grant != key);
                                draft.grants.extend(on.then(|| key.to_owned()));
                            },
                            cx,
                        );
                    }))
                    .into_any_element(),
            )
        });
        body.extend(grants);
        let name = draft.name.trim().to_owned();
        let save = OrgAction::SaveCustomRole {
            role: draft.role,
            name: name.clone(),
            base: draft.base,
            grants: draft.grants.clone(),
        };
        body.push(
            div()
                .flex()
                .gap(Space::Tight.px(window, cx))
                .child(
                    Button::new("save-role", "Save role")
                        .disabled(name.is_empty())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            store::send(Action::Org(id, save.clone()), cx);
                            this.draft = None;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("cancel-role", "Cancel")
                        .variant(Variant::Ghost)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.draft = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        );
        body
    }
}

impl Render for OrgSettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(account) = account(self.account, cx).filter(|a| my_role(a) >= Role::Admin) else {
            return empty_state(
                "Org settings",
                "Only admins of this org can change these.",
                window,
                cx,
            )
            .into_any_element();
        };
        // A change the org refused comes back as a problem and nothing else: the form then shows what the org has.
        let problem = store::state(cx)
            .notices
            .iter()
            .filter(|notice| notice.problem)
            .map(|notice| notice.id)
            .max()
            .unwrap_or(0);
        match &mut self.form {
            Some((values, heard, form)) if *values != account.policy || problem > *heard => {
                (*values, *heard) = (account.policy.clone(), problem);
                let new = (*account.policy).clone();
                form.update(cx, |form, cx| form.update(new, window, cx));
            }
            Some(_) => {}
            None => {
                let id = account.id;
                let values = (*account.policy).clone();
                let form = cx.new(|_| {
                    PolicyForm::new(values, move |key, value, _, cx| {
                        let changes = vec![(key.to_owned(), value)];
                        store::send(Action::Org(id, OrgAction::ChangePolicy(changes)), cx)
                    })
                });
                self.form = Some((account.policy.clone(), problem, form));
            }
        }
        let mut body = pictures(&account, window, cx);
        body.extend(self.roles(&account, window, cx));
        body.extend(
            self.form
                .iter()
                .map(|(.., form)| form.clone().into_any_element()),
        );
        page("Org settings", body, window, cx)
    }
}
