//! The dialogs on one message: sending it on, and showing it to those who handle reports.

use oniontato_client_core::{
    AccountId, Id,
    action::OrgAction,
    state::{Account, Body, Conversation, Membership, Message, Transfer},
};
use oniontato_policy::keys;
use oniontato_ui_kit::{
    note, row,
    text::{REPORT_SEEN_BY, REPORT_WORD, encryption_words},
};
use parallax::{
    gpui::Role,
    prelude::*,
    widgets::{
        Space, Text,
        button::elastic::Variant,
        dialog::Modals,
        generic::{Button, Checkbox, TextField},
    },
};

use super::{composer::blocked, send};
use crate::store;

fn close(window: &mut Window, cx: &mut App) {
    if let Err(error) = Modals::close(window, cx) {
        log::warn!("cannot close the dialog: {error}");
    }
}

fn open<V: Render + 'static>(title: &'static str, view: V, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| {
        store::observe(window, cx, |_, _, cx| cx.notify()).detach();
        view
    });
    let opened = Modals::open(window, cx, move |dialog, _, _| {
        let view = view.clone();
        dialog.title(title).content(move |_, _, _| view)
    });
    if let Err(error) = opened {
        log::error!("cannot open the dialog: {error}");
    }
}

/// The message a dialog is about, as it stands now.
struct About {
    account: AccountId,
    conversation: Id,
    message: Id,
}

impl About {
    fn found<'a>(
        &self,
        account: Option<&'a Account>,
    ) -> Option<(&'a Account, &'a Conversation, &'a Message)> {
        let account = account?;
        let conversation = super::found(account, self.conversation)?;
        let timeline = account.timelines.get(&self.conversation)?;
        let aside = account.aside.iter().flat_map(|aside| &aside.messages);
        let message = timeline
            .messages
            .iter()
            .chain(aside)
            .find(|m| m.key == self.message)?;
        Some((account, conversation, message))
    }
}

pub(super) fn forward(
    account: AccountId,
    conversation: Id,
    message: Id,
    window: &mut Window,
    cx: &mut App,
) {
    let about = About {
        account,
        conversation,
        message,
    };
    open("Forward to", Forward(about), window, cx);
}

pub(super) fn report(
    account: AccountId,
    conversation: Id,
    message: Id,
    window: &mut Window,
    cx: &mut App,
) {
    let view = Report {
        about: About {
            account,
            conversation,
            message,
        },
        reason: SharedString::default(),
        include_text: false,
    };
    open("Report message", view, window, cx);
}

struct Forward(About);

impl Render for Forward {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = store::state(cx);
        let about = &self.0;
        let Some((account, _, message)) = about.found(super::account_in(&state, about.account))
        else {
            return Text::muted("That message is gone.").into_any_element();
        };
        let missing = matches!(&message.body, Body::Text { files, .. }
            if files.iter().any(|f| !matches!(f.transfer, Transfer::Local(_))));
        if missing {
            return note("Download the message's files before you forward it.").into_any_element();
        }
        let (id, from, key) = (about.account, about.conversation, about.message);
        let places: Vec<_> = account
            .conversations
            .iter()
            .filter(|c| {
                c.id != from && c.membership == Membership::Joined && blocked(account, c).is_none()
            })
            .map(|c| {
                let to = c.id;
                row(
                    SharedString::from(format!("to-{:?}", to.0)),
                    false,
                    window,
                    cx,
                )
                .role(Role::Button)
                .aria_label(SharedString::from(c.title.clone()))
                .on_click(move |_, window, cx| {
                    let action = OrgAction::Forward {
                        conversation: from,
                        message: key,
                        to,
                    };
                    send(id, action, cx);
                    close(window, cx);
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(Text::body(c.title.clone())),
                )
                .children(
                    c.server_readable
                        .then(|| Text::caption(encryption_words(true))),
                )
            })
            .collect();
        let nowhere = places
            .is_empty()
            .then(|| Text::muted("There is no other conversation you can write in."));
        div()
            .id("forward-to")
            .max_h(rems(20.))
            .overflow_y_scroll()
            .children(places)
            .children(nowhere)
            .into_any_element()
    }
}

struct Report {
    about: About,
    reason: SharedString,
    include_text: bool,
}

impl Render for Report {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = store::state(cx);
        let about = &self.about;
        let Some((account, conversation, _)) =
            about.found(super::account_in(&state, about.account))
        else {
            return Text::muted("That message is gone.").into_any_element();
        };
        let (id, c, key) = (about.account, about.conversation, about.message);
        let offered = account
            .policy
            .flag(keys::MODERATION_REPORT_INCLUDES_MESSAGE);
        let include = offered.then(|| {
            Checkbox::new("include-text", self.include_text)
                .label("Send the message's text along")
                .on_change(cx.listener(|this, on: &bool, _, cx| {
                    this.include_text = *on;
                    cx.notify();
                }))
        });
        let reason = self.reason.trim().to_owned();
        let include_text = self.include_text && offered;
        div()
            .flex()
            .flex_col()
            .gap(Space::Related.px(window, cx))
            .child(
                TextField::new("reason", self.reason.clone())
                    .label("What is wrong")
                    .on_change(cx.listener(|this, text: &SharedString, _, cx| {
                        this.reason = text.clone();
                        cx.notify();
                    })),
            )
            .children(include)
            .child(note(REPORT_SEEN_BY))
            .children((!conversation.server_readable).then(|| note(REPORT_WORD)))
            .child(
                Button::new("send-report", "Send report")
                    .variant(Variant::Primary)
                    .disabled(reason.is_empty())
                    .on_click(move |_, window, cx| {
                        let action = OrgAction::Report {
                            conversation: c,
                            message: key,
                            reason: reason.clone(),
                            include_text,
                        };
                        send(id, action, cx);
                        close(window, cx);
                    }),
            )
            .into_any_element()
    }
}
