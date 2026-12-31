//! The org's policy, for admins: the form the dashboard also shows.

use std::sync::Arc;

use oniontato_client_core::{AccountId, Action, action::OrgAction, state::Role};
use oniontato_policy::Policy;
use oniontato_ui_kit::{empty_state, policy_form::PolicyForm};
use parallax::prelude::*;

use super::{account, follow, my_role, page};
use crate::store;

pub struct OrgSettingsPage {
    account: AccountId,
    /// The form and the values it was made from: new values make a new form.
    form: Option<(Arc<Policy>, Entity<PolicyForm>)>,
    _state: Subscription,
}

impl OrgSettingsPage {
    pub fn new(account: AccountId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            account,
            form: None,
            _state: follow(window, cx),
        }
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
        if self
            .form
            .as_ref()
            .is_none_or(|(values, _)| *values != account.policy)
        {
            let id = account.id;
            let values = (*account.policy).clone();
            let form = cx.new(|_| {
                PolicyForm::new(values, move |key, value, _, cx| {
                    store::send(
                        Action::Org(id, OrgAction::ChangePolicy(vec![(key.to_owned(), value)])),
                        cx,
                    )
                })
            });
            self.form = Some((account.policy.clone(), form));
        }
        let body = self
            .form
            .iter()
            .map(|(_, form)| form.clone().into_any_element())
            .collect();
        page("Org settings", body, window, cx)
    }
}
