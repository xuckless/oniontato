//! One conversation: header, messages, composer and the member panel.

mod composer;
mod create;
mod header;
mod members;
mod messages;

use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use oniontato_client_core::{
    AccountId, Action, AppState, Id,
    action::OrgAction,
    state::{Account, Body, Connection, Conversation, Message, OrgPage},
};
use oniontato_ui_kit::empty_state;
use parallax::{
    gpui::{ScrollHandle, Subscription},
    prelude::*,
    widgets::text_field::{Chord, Command, TextField, TextFieldEvent, Unit},
};

pub use create::open_create_dialog;

use crate::{app::ONE_PANE, store};

pub fn init(cx: &mut App) {
    parallax_rich_text::init(cx);
}

/// What the composer is writing.
#[derive(Clone, Default, PartialEq)]
enum Composing {
    #[default]
    New,
    Reply {
        seq: u64,
        to: SharedString,
    },
    Edit {
        message: Id,
    },
}

pub struct ConversationPane {
    account: AccountId,
    conversation: Id,
    field: Entity<TextField>,
    composing: Composing,
    /// Attached, not sent yet.
    files: Vec<PathBuf>,
    /// Why the last send was not done.
    problem: Option<SharedString>,
    members_open: bool,
    scroll: ScrollHandle,
    /// The newest message drawn: a new one scrolls to the end.
    newest: Option<Id>,
    _subscriptions: [Subscription; 3],
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

fn name_of(account: &Account, user: Id) -> SharedString {
    account
        .members
        .get(&user)
        .map_or_else(|| "Someone".into(), |m| m.display_name.clone().into())
}

fn send(account: AccountId, action: OrgAction, cx: &mut App) {
    store::send(Action::Org(account, action), cx);
}

fn account_in(state: &AppState, id: AccountId) -> Option<&Account> {
    state.accounts.iter().find(|a| a.id == id).map(|a| &**a)
}

fn draft(state: &AppState, account: AccountId, conversation: Id) -> String {
    account_in(state, account)
        .and_then(|a| found(a, conversation))
        .map(|c| c.draft.clone())
        .unwrap_or_default()
}

fn found(account: &Account, conversation: Id) -> Option<&Conversation> {
    account.conversations.iter().find(|c| c.id == conversation)
}

impl ConversationPane {
    pub fn new(
        account: AccountId,
        conversation: Id,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = draft(&store::state(cx), account, conversation);
        let field = cx.new(|cx| {
            TextField::new("composer", cx)
                .label("Message")
                .placeholder("Message")
                .multi_line(1, Some(8), Some(Chord::Plain))
        });
        field.update(cx, |field, cx| {
            field.set_text(&draft, window, cx);
            field.focus(window, cx);
        });
        let subscriptions = [
            cx.subscribe_in(&field, window, Self::typed),
            store::observe(window, cx, Self::changed),
            cx.observe_window_activation(window, Self::changed),
        ];
        let mut pane = Self {
            account,
            conversation,
            field,
            composing: Composing::New,
            files: Vec::new(),
            problem: None,
            members_open: false,
            scroll: ScrollHandle::new(),
            newest: None,
            _subscriptions: subscriptions,
        };
        pane.changed(window, cx);
        pane
    }

    fn typed(
        &mut self,
        field: &Entity<TextField>,
        event: &TextFieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TextFieldEvent::Submit => self.submit(window, cx),
            TextFieldEvent::Change => {
                self.problem = None;
                // An edit is not a draft.
                if !matches!(self.composing, Composing::Edit { .. }) {
                    let text = field.read(cx).text().to_owned();
                    send(
                        self.account,
                        OrgAction::SetDraft {
                            conversation: self.conversation,
                            text,
                        },
                        cx,
                    );
                }
                cx.notify();
            }
            _ => {}
        }
    }

    /// Follows the store: scrolls to what is new, marks it read and drops an edit whose message is gone.
    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = store::state(cx);
        cx.notify();
        let Some(account) = account_in(&state, self.account) else {
            return;
        };
        let messages = account
            .timelines
            .get(&self.conversation)
            .map_or(&[][..], |t| &t.messages);
        let newest = messages.last().map(|m| m.key);
        if newest != self.newest {
            self.newest = newest;
            self.scroll.scroll_to_bottom();
        }
        if window.is_window_active()
            && found(account, self.conversation).is_some_and(|c| c.unread > 0)
        {
            send(self.account, OrgAction::MarkRead(self.conversation), cx);
        }
        if let Composing::Edit { message } = self.composing
            && !messages
                .iter()
                .any(|m| m.key == message && m.body != Body::Deleted)
        {
            self.compose(Composing::New, "", window, cx);
        }
    }

    /// The composer's only transition. Entering an edit fills the field with `text`; leaving one brings the draft back.
    fn compose(
        &mut self,
        next: Composing,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = match (&self.composing, &next) {
            (_, Composing::Edit { .. }) => Some(text.to_owned()),
            (Composing::Edit { .. }, _) => {
                Some(draft(&store::state(cx), self.account, self.conversation))
            }
            _ => None,
        };
        self.composing = next;
        self.problem = None;
        self.field.update(cx, |field, cx| {
            if let Some(text) = text {
                field.set_text(&text, window, cx);
            }
            field.focus(window, cx);
        });
        cx.notify();
    }

    fn edit(&mut self, message: &Message, window: &mut Window, cx: &mut Context<Self>) {
        if let Body::Text { text, .. } = &message.body {
            self.compose(
                Composing::Edit {
                    message: message.key,
                },
                text,
                window,
                cx,
            );
        }
    }

    /// Up in an empty composer edits the newest message of one's own.
    fn up(&mut self, command: &Command, window: &mut Window, cx: &mut Context<Self>) {
        if *command
            != (Command::Move {
                unit: Unit::Line,
                forward: false,
            })
            || !self.field.read(cx).text().is_empty()
        {
            return;
        }
        let state = store::state(cx);
        let Some(account) = account_in(&state, self.account) else {
            return;
        };
        let last = account.timelines.get(&self.conversation).and_then(|t| {
            t.messages
                .iter()
                .rev()
                .find(|m| messages::may_edit(account, m, now_ms()))
        });
        if let Some(message) = last {
            cx.stop_propagation();
            self.edit(message, window, cx);
        }
    }

    /// Escape closes the innermost thing: an edit or reply, the panel, then the conversation.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing != Composing::New {
            self.compose(Composing::New, "", window, cx);
        } else if self.members_open {
            self.members_open = false;
            cx.notify();
        } else {
            send(self.account, OrgAction::Open(OrgPage::Home), cx);
        }
    }
}

impl Render for ConversationPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = store::state(cx);
        let shown =
            account_in(&state, self.account).and_then(|a| Some((a, found(a, self.conversation)?)));
        let Some((account, conversation)) = shown else {
            return empty_state(
                "This conversation is gone",
                "Choose another from the list.",
                window,
                cx,
            )
            .into_any_element();
        };
        let narrow = window.viewport_size().width < px(ONE_PANE);
        let members = self
            .members_open
            .then(|| self.members(account, conversation, window, cx));
        let talk = (!narrow || members.is_none()).then(|| {
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(self.messages(account, conversation, window, cx))
                .child(self.composer(account, conversation, window, cx))
        });
        let offline =
            (account.connection != Connection::Online).then(|| self.offline(account, window, cx));
        div()
            .size_full()
            .flex()
            .flex_col()
            .on_key_down(
                cx.listener(|this, event: &parallax::gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        this.escape(window, cx);
                    }
                }),
            )
            .child(self.header(account, conversation, window, cx))
            .children(offline)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .children(talk)
                    .children(members),
            )
            .into_any_element()
    }
}
