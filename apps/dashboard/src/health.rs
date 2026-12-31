//! The Health page, and the one line that says the worst. What is wrong and what to do is the server's to say.

use oniontato_admin_api::{Check, CheckState};
use oniontato_ui_kit::text::date;
use parallax::prelude::*;

use crate::{
    dashboard::{Dashboard, Page},
    pages::{button, line},
    server::Link,
};

/// A state in words: colour is never what tells them apart.
fn state(check: &Check) -> &'static str {
    match check.state() {
        CheckState::Fine => "Fine",
        CheckState::Look => "Look at it",
        CheckState::Broken => "Broken",
    }
}

impl Dashboard {
    /// The worst of the server's checks, in one line; None while there is no server to ask.
    pub fn health_line(&self) -> Option<String> {
        let Link::Up { seen, .. } = &self.link else {
            return None;
        };
        let worst = seen.status.worst.as_ref()?;
        Some(match worst.state() {
            CheckState::Fine => "Health: everything checked is fine".to_owned(),
            _ => format!("Health: {}: {}", state(worst).to_lowercase(), worst.title),
        })
    }

    /// The line, and the way to the rest of it.
    pub(crate) fn health_summary(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(worst) = self.health_line() else {
            return Vec::new();
        };
        vec![
            crate::pages::text(worst),
            button("health", "See all checks", cx, |this, cx| {
                this.go(Page::Health, cx)
            }),
        ]
    }

    pub(crate) fn health(
        &self,
        checks: &[Check],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        checks
            .iter()
            .map(|check| {
                let mut said = vec![format!("{}. {}", state(check), check.means)];
                said.extend(Some(check.next.clone()).filter(|next| !next.is_empty()));
                said.extend(check.at.map(|at| format!("({})", date(at))));
                line(check.title.clone(), said.join(" "), Vec::new(), window, cx)
            })
            .collect()
    }
}
