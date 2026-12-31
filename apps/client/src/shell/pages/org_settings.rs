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
    /// The form, the last values the org sent it, and the newest problem there was then.
    form: Option<(Arc<Policy>, u64, Entity<PolicyForm>)>,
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
        let body = self
            .form
            .iter()
            .map(|(.., form)| form.clone().into_any_element())
            .collect();
        page("Org settings", body, window, cx)
    }
}
