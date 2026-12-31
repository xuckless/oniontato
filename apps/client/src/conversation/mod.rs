//! One conversation: header, messages, composer and the member panel.

mod aside;
mod composer;
mod create;
mod dialogs;
mod header;
mod members;
mod messages;
mod settings;
mod timeline;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use oniontato_client_core::{
    AccountId, Action, AppState, Id,
    action::OrgAction,
    state::{Account, Body, Connection, Conversation, ConversationKind, Message, OrgPage, Role},
};
use oniontato_ui_kit::{empty_state, text::now_ms};
use parallax::{
    gpui::{DismissEvent, EntityId, Global, Subscription},
    prelude::*,
    widgets::text_field::{Chord, Command, TextField, TextFieldEvent, Unit},
};

pub use create::open_create_dialog;
pub use header::CALLS_MAY_FAIL;
pub use messages::REACTIONS;

use crate::{app::ONE_PANE, store};

/// The conversations someone is looking at: what each pane shows while its window is the active one.
#[derive(Default)]
struct Watched(HashMap<EntityId, (AccountId, Id)>);

impl Global for Watched {}

/// Whether what arrives in this conversation is being read as it comes.
pub fn watched(account: AccountId, conversation: Id, cx: &App) -> bool {
    cx.try_global::<Watched>()
        .is_some_and(|w| w.0.values().any(|seen| *seen == (account, conversation)))
}

/// Where a pane scrolls to once its timeline holds it: the conversation and the message's number.
#[derive(Default)]
struct Wanted(Option<(AccountId, Id, u64)>);

impl Global for Wanted {}

/// Opens a conversation at one of its messages.
pub fn show_message(account: AccountId, conversation: Id, seq: u64, cx: &mut App) {
    cx.set_global(Wanted(Some((account, conversation, seq))));
    send(
        account,
        OrgAction::Open(OrgPage::Conversation(conversation)),
        cx,
    );
    send(account, OrgAction::ShowMessage { conversation, seq }, cx);
}

/// Whose messages are hidden until asked for.
pub fn is_blocked(account: &Account, user: Id) -> bool {
    account.members.get(&user).is_some_and(|m| m.blocked)
}

/// The other person of a direct conversation whom this person blocked.
pub fn blocked_direct(account: &Account, conversation: &Conversation) -> bool {
    conversation.kind == ConversationKind::Direct
        && conversation
            .members
            .iter()
            .any(|member| is_blocked(account, *member))
}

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

/// What this person may change here. The server's table (`RIGHTS` in its conversations.rs), which decides again.
struct Rights {
    update: bool,
    add: bool,
    remove: bool,
    delete: bool,
    pin: bool,
}

impl Rights {
    fn of(conversation: &Conversation) -> Self {
        // Who made it, or an admin of the org.
        let manages = conversation.my_role >= Role::Admin;
        let moderates = conversation.my_role >= Role::Moderator;
        let [update, add, remove, delete, pin] = match conversation.kind {
            ConversationKind::Direct => [true, false, false, true, true],
            ConversationKind::Group => [true, true, manages, manages, true],
            ConversationKind::Channel => [manages, manages, manages, manages, moderates],
        };
        Self {
            update,
            add,
            remove,
            delete,
            pin,
        }
    }
}

/// Where a pane stands, which says what leaving it means.
enum Host {
    /// The main window: it goes back to the org.
    Page,
    /// Beside a call: the call window closes it, on [`DismissEvent`].
    Call,
}

pub struct ConversationPane {
    host: Host,
    account: AccountId,
    conversation: Id,
    field: Entity<TextField>,
    composing: Composing,
    /// Attached, not sent yet.
    files: Vec<PathBuf>,
    /// Why the last send was not done.
    problem: Option<SharedString>,
    members_open: bool,
    drafts: settings::Drafts,
    feed: timeline::Feed,
    /// What the thread's composer writes.
    thread_field: Entity<TextField>,
    /// Messages of blocked people the person asked to see.
    revealed: HashSet<Id>,
    _subscriptions: [Subscription; 4],
}

pub fn name_of(account: &Account, user: Id) -> SharedString {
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
        let thread_field = cx.new(|cx| {
            TextField::new("thread-composer", cx)
                .label("Reply in thread")
                .placeholder("Reply in thread")
                .multi_line(1, Some(6), Some(Chord::Plain))
        });
        let subscriptions = [
            cx.subscribe_in(&field, window, Self::typed),
            cx.subscribe_in(&thread_field, window, |this, _, event, window, cx| {
                if matches!(event, TextFieldEvent::Submit) {
                    this.reply_in_thread(window, cx);
                }
            }),
            store::observe(window, cx, Self::changed),
            cx.observe_window_activation(window, Self::changed),
        ];
        let feed = timeline::Feed::new();
        let pane = cx.weak_entity();
        // Reaching the end again marks as read what is there, and leaving it shows the way back.
        feed.list.set_scroll_handler(move |_, window, cx| {
            let pane = pane.clone();
            window.defer(cx, move |window, cx| {
                // The pane may be gone by then.
                pane.update(cx, |pane, cx| pane.changed(window, cx)).ok();
            });
        });
        let shown = cx.entity_id();
        cx.on_release(move |_, cx| {
            cx.default_global::<Watched>().0.remove(&shown);
        })
        .detach();
        let mut pane = Self {
            host: Host::Page,
            account,
            conversation,
            field,
            composing: Composing::New,
            files: Vec::new(),
            problem: None,
            members_open: false,
            drafts: Default::default(),
            feed,
            thread_field,
            revealed: HashSet::new(),
            _subscriptions: subscriptions,
        };
        pane.changed(window, cx);
        pane
    }

    /// The pane as the chat beside a call.
    pub fn in_call(mut self) -> Self {
        self.host = Host::Call;
        self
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

    /// Follows the store: takes new messages, marks read those in view and drops an edit whose message is gone.
    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = store::state(cx);
        cx.notify();
        let (shown, here) = (cx.entity_id(), (self.account, self.conversation));
        let watched = &mut cx.default_global::<Watched>().0;
        match window.is_window_active() {
            true => watched.insert(shown, here),
            false => watched.remove(&shown),
        };
        let Some(account) = account_in(&state, self.account) else {
            return;
        };
        let timeline = account.timelines.get(&self.conversation);
        self.feed
            .take(timeline.cloned().unwrap_or_default(), account.me);
        let messages = timeline.map_or(&[][..], |t| &t.messages);
        if let Some(&Wanted(Some((account, conversation, seq)))) = cx.try_global()
            && (account, conversation) == here
            && let Some(at) = messages.iter().position(|m| m.seq == seq)
        {
            self.feed.show(at);
            cx.set_global(Wanted(None));
        }
        if window.is_window_active()
            && self.feed.list.is_following_tail()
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

    /// Escape closes the innermost thing: an edit or reply, a panel, then the conversation.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = store::state(cx);
        let aside = account_in(&state, self.account)
            .is_some_and(|a| aside::open_in(a, self.conversation).is_some());
        if self.composing != Composing::New {
            self.compose(Composing::New, "", window, cx);
        } else if aside {
            send(self.account, OrgAction::CloseAside, cx);
        } else if self.members_open {
            self.members_open = false;
            cx.notify();
        } else {
            match self.host {
                Host::Page => send(self.account, OrgAction::Open(OrgPage::Home), cx),
                Host::Call => cx.emit(DismissEvent),
            }
        }
    }
}

impl EventEmitter<DismissEvent> for ConversationPane {}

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
        // One panel beside the conversation at a time; a thread or the pins, asked for from a message, go over the
        // members.
        let side = match aside::open_in(account, conversation.id) {
            Some(aside) => Some(
                self.aside(account, conversation, aside, window, cx)
                    .into_any_element(),
            ),
            None => self.members_open.then(|| {
                self.members(account, conversation, window, cx)
                    .into_any_element()
            }),
        };
        let talk = (!narrow || side.is_none()).then(|| {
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
                    .children(side),
            )
            .into_any_element()
    }
}
