//! The timeline: every message body, its files, reactions, delivery and actions.

use std::sync::Arc;

use oniontato_client_core::{
    AccountId, Id,
    action::OrgAction,
    state::{
        Account, AsideKind, Body, CallOutcome, Connection, Conversation, Delivery, File,
        Membership, Message, Older, Role, Transfer, call_end_words,
    },
};
use oniontato_policy::keys;
use oniontato_ui_kit::{
    avatar, empty_state, image_source, note,
    text::{SAVED_FILE, bytes, clock, date, now_ms},
    theme::potato,
};
use parallax::{
    gpui::{ClipboardItem, ImageSource, WeakEntity, img, list},
    prelude::*,
    widgets::{
        AvatarSize, ContextMenu, MenuItem, ProgressBar, Space, Spinner, Text,
        button::elastic::Variant, generic::Button,
    },
};
use parallax_rich_text::text::TextView;

use super::{
    Composing, ConversationPane, Rights, dialogs, is_blocked, name_of, send, timeline::HEAD,
};
use crate::store;

pub const REACTIONS: [&str; 6] = ["👍", "❤️", "😂", "🎉", "😮", "😢"];
/// Said where an encrypted conversation went on before this device could read it.
const MISSED: &str = "Messages from before you joined can't be read on this device.";
/// Messages of one person this close together share a name line.
const SAME_RUN_MS: i64 = 5 * 60_000;

/// Whether `setting` still lets this person change a message of their own.
fn own_within(
    account: &Account,
    message: &Message,
    setting: &str,
    window_setting: &str,
    now: i64,
) -> bool {
    message.sender == account.me
        && message.body != Body::Deleted
        && account.policy.flag(setting)
        && account
            .policy
            .limit(window_setting)
            .is_none_or(|ms| now.saturating_sub(message.sent_at) <= ms as i64)
}

pub(super) fn may_edit(account: &Account, message: &Message, now: i64) -> bool {
    matches!(message.body, Body::Text { .. })
        && own_within(
            account,
            message,
            keys::MESSAGES_EDITING,
            keys::MESSAGES_EDIT_WINDOW_MS,
            now,
        )
}

/// A body as one line, for quotes.
pub(super) fn line(body: &Body) -> String {
    match body {
        Body::Text { text, files } if text.is_empty() => files
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        Body::Text { text, .. } => text.lines().next().unwrap_or_default().to_owned(),
        Body::Deleted => "Message deleted".into(),
        Body::Call {
            video,
            outcome,
            end,
        } => {
            let kind = if *video { "video" } else { "voice" };
            let line = match outcome {
                CallOutcome::Missed => format!("Missed {kind} call"),
                CallOutcome::Ended { duration_ms } => {
                    let seconds = duration_ms / 1000;
                    format!("{kind} call, {}:{:02}", seconds / 60, seconds % 60)
                }
            };
            match call_end_words(*end) {
                Some(why) => format!("{line} · {why}"),
                None => line,
            }
        }
        Body::Note(note) => note.clone(),
        Body::Unreadable => "This message couldn't be decrypted.".into(),
    }
}

fn file(
    account: AccountId,
    session_only: bool,
    conversation: Id,
    message: Id,
    file: &File,
    window: &Window,
    cx: &App,
) -> Div {
    let id = file.id;
    // Nothing of a session-only org may be saved, so there is nothing to ask for.
    let fetch = |label: &'static str| {
        if session_only {
            return note("This org keeps nothing on this computer, so files can't be saved.")
                .into_any_element();
        }
        Button::new(SharedString::from(format!("get-{:?}", id.0)), label)
            .variant(Variant::Secondary)
            .on_click(move |_, _, cx| {
                send(
                    account,
                    OrgAction::Download {
                        conversation,
                        message,
                        file: id,
                    },
                    cx,
                )
            })
            .into_any_element()
    };
    let state = match &file.transfer {
        Transfer::Remote => fetch("Download"),
        Transfer::Running(done) => {
            ProgressBar::new(SharedString::from(format!("progress-{:?}", id.0)))
                .range(0., 1.)
                .value(Some(*done))
                .into_any_element()
        }
        Transfer::Local(path) => {
            let path = path.clone();
            div()
                .child(note(SAVED_FILE))
                .child(
                    Button::new(SharedString::from(format!("open-{:?}", id.0)), "Open")
                        .variant(Variant::Secondary)
                        .on_click(move |_, _, cx| cx.open_with_system(&path)),
                )
                .into_any_element()
        }
        Transfer::Expired => Text::caption("No longer on the server").into_any_element(),
        Transfer::Failed(why) => div()
            .child(Text::caption(why.clone()))
            .child(fetch("Try again"))
            .into_any_element(),
    };
    let thumbnail = file.thumbnail.as_ref().and_then(image_source);
    div()
        .flex()
        .flex_col()
        .gap(Space::Inline.px(window, cx))
        .max_w(rems(24.))
        .p(Space::Tight.px(window, cx))
        .border_1()
        .border_color(cx.theme().colors.border)
        .rounded(cx.theme().radius.md)
        .children(thumbnail.map(|source| img(source).max_w_full().max_h(rems(16.))))
        .child(Text::body(file.name.clone()))
        .child(Text::caption(bytes(file.size)))
        .child(state)
}

/// Whether files of an unsent message are still on their way up.
fn uploading(body: &Body) -> bool {
    matches!(body, Body::Text { files, .. }
        if files.iter().any(|file| matches!(file.transfer, Transfer::Running(_))))
}

/// What the message's menu offers this person.
fn menu(
    account: &Account,
    conversation: &Conversation,
    message: &Message,
    pane: &WeakEntity<ConversationPane>,
) -> Vec<MenuItem> {
    let (id, c, key, now) = (account.id, conversation.id, message.key, now_ms());
    let alive = !matches!(message.body, Body::Deleted | Body::Note(_));
    let does = |label: &'static str, action: OrgAction| {
        MenuItem::new(label).on_select(move |_, cx| send(id, action.clone(), cx))
    };
    let mut items = Vec::new();
    let policy = &account.policy;
    // Only what the server has numbered can be answered, pinned, sent on or reported.
    let numbered = alive && message.seq != 0;
    if numbered && policy.flag(keys::MESSAGES_REPLIES) {
        let (pane, seq, to) = (pane.clone(), message.seq, name_of(account, message.sender));
        items.push(MenuItem::new("Reply").on_select(move |window, cx| {
            let next = Composing::Reply {
                seq,
                to: to.clone(),
            };
            pane.update(cx, |pane, cx| pane.compose(next, "", window, cx))
                .ok();
        }));
    }
    if numbered && policy.flag(keys::MESSAGES_THREADS) {
        let root = message.thread.unwrap_or(message.seq);
        items.push(does(
            "Reply in thread",
            OrgAction::OpenAside {
                conversation: c,
                kind: AsideKind::Thread(root),
            },
        ));
    }
    if alive && policy.flag(keys::MESSAGES_REACTIONS) {
        items.push(MenuItem::submenu(
            "React",
            REACTIONS.map(|emoji| {
                does(
                    emoji,
                    OrgAction::React {
                        conversation: c,
                        message: key,
                        emoji: emoji.into(),
                    },
                )
            }),
        ));
    }
    if let Body::Text { text, .. } = &message.body
        && policy.flag(keys::MESSAGES_COPYING)
    {
        let text = text.clone();
        items.push(MenuItem::new("Copy text").on_select(move |_, cx| {
            cx.write_clipboard(
                parallax::gpui::ClipboardKind::Standard,
                ClipboardItem::new_string(text.clone()),
            );
        }));
    }
    if numbered
        && Rights::of(conversation).pin
        && policy.number(keys::MESSAGES_PINS_PER_CHANNEL) > 0
    {
        let pinned = conversation.pinned.contains(&message.seq);
        items.push(does(
            if pinned { "Unpin" } else { "Pin" },
            OrgAction::Pin {
                conversation: c,
                message: key,
                pinned: !pinned,
            },
        ));
    }
    if numbered
        && matches!(message.body, Body::Text { .. })
        && policy.flag(keys::MESSAGES_FORWARDING)
    {
        items.push(MenuItem::new("Forward").on_select(move |window, cx| {
            dialogs::forward(id, c, key, window, cx);
        }));
    }
    if numbered && message.sender != account.me {
        items.push(MenuItem::new("Report").on_select(move |window, cx| {
            dialogs::report(id, c, key, window, cx);
        }));
    }
    if may_edit(account, message, now) {
        let (pane, message) = (pane.clone(), message.clone());
        items.push(MenuItem::new("Edit").on_select(move |window, cx| {
            pane.update(cx, |pane, cx| pane.edit(&message, window, cx))
                .ok();
        }));
    }
    if own_within(
        account,
        message,
        keys::MESSAGES_DELETING,
        keys::MESSAGES_DELETE_WINDOW_MS,
        now,
    ) {
        items.push(
            does(
                "Delete",
                OrgAction::Delete {
                    conversation: c,
                    message: key,
                },
            )
            .danger(),
        );
    } else if alive
        && message.sender != account.me
        && conversation.my_role >= Role::Moderator
        && account.policy.flag(keys::MESSAGES_MODERATOR_REMOVAL)
    {
        items.push(
            does(
                "Remove",
                OrgAction::Remove {
                    conversation: c,
                    message: key,
                },
            )
            .danger(),
        );
    }
    items
}

impl ConversationPane {
    pub(super) fn message(
        &self,
        account: &Account,
        conversation: &Conversation,
        all: &[Message],
        at: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let message = &all[at];
        let (id, c, key) = (account.id, conversation.id, message.key);
        let before = at.checked_sub(1).map(|i| &all[i]);
        let day = date(message.sent_at);
        let new_day = before.is_none_or(|m| date(m.sent_at) != day);
        let continues = !new_day
            && message.reply_to.is_none()
            && before.is_some_and(|m| {
                m.sender == message.sender
                    && !matches!(m.body, Body::Note(_))
                    && message.sent_at - m.sent_at < SAME_RUN_MS
            });
        let separator = new_day.then(|| div().flex().justify_center().child(Text::caption(day)));
        if let Body::Note(note) = &message.body {
            return div()
                .children(separator)
                .child(
                    div()
                        .flex()
                        .justify_center()
                        .child(Text::caption(note.clone())),
                )
                .into_any_element();
        }
        if is_blocked(account, message.sender) && !self.revealed.contains(&key) {
            let show = Button::new(SharedString::from(format!("reveal-{:?}", key.0)), "Show")
                .variant(Variant::Ghost)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.revealed.insert(key);
                    // The row is another height now.
                    this.feed
                        .list
                        .remeasure_items(0..this.feed.list.item_count());
                    cx.notify();
                }));
            return div()
                .children(separator)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(Space::Tight.px(window, cx))
                        .child(note("Message from someone you blocked."))
                        .child(show),
                )
                .into_any_element();
        }
        let sender = account.members.get(&message.sender);
        let name = name_of(account, message.sender);
        let quote = message.reply_to.map(|seq| {
            let quoted = all.iter().find(|m| m.seq == seq).map_or_else(
                || "a message that isn't loaded".to_owned(),
                |m| match is_blocked(account, m.sender) {
                    true => "a message from someone you blocked".to_owned(),
                    false => format!("{}: {}", name_of(account, m.sender), line(&m.body)),
                },
            );
            div()
                .truncate()
                .child(Text::caption(format!("Replying to {quoted}")))
        });
        let body = match &message.body {
            Body::Text { text, files } => div()
                .flex()
                .flex_col()
                .gap(Space::Tight.px(window, cx))
                .children((!text.is_empty()).then(|| {
                    TextView::markdown(SharedString::from(format!("md-{:?}", key.0)), text.clone())
                        .selectable(account.policy.flag(keys::MESSAGES_COPYING))
                        // A message must not make this device fetch anything: that would tell a stranger who read it.
                        .image_source(|_| ImageSource::Custom(Arc::new(|_, _| None)))
                }))
                .children(
                    files
                        .iter()
                        .map(|f| file(id, account.session_only, c, key, f, window, cx)),
                ),
            other => div().child(Text::muted(line(other))),
        };
        let reactions = (!message.reactions.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap(Space::Inline.px(window, cx))
                .children(message.reactions.iter().map(|(emoji, who)| {
                    let action = OrgAction::React {
                        conversation: c,
                        message: key,
                        emoji: emoji.clone(),
                    };
                    let variant = if who.contains(&account.me) {
                        Variant::Secondary
                    } else {
                        Variant::Ghost
                    };
                    let reacts = account.policy.flag(keys::MESSAGES_REACTIONS);
                    Button::new(
                        SharedString::from(format!("r-{:?}-{emoji}", key.0)),
                        format!("{emoji} {}", who.len()),
                    )
                    .variant(variant)
                    // Taking one's own back is always fine.
                    .disabled(!reacts && !who.contains(&account.me))
                    .on_click(move |_, _, cx| send(id, action.clone(), cx))
                }))
        });
        let mut marks: Vec<&str> = Vec::new();
        marks.extend(message.forwarded.then_some("Forwarded"));
        marks.extend(
            conversation
                .pinned
                .contains(&message.seq)
                .then_some("Pinned"),
        );
        marks.extend(message.edited.then_some("Edited"));
        marks.extend(message.disappears_at.is_some().then_some("Disappears"));
        let failed = match &message.delivery {
            Delivery::Sending => {
                marks.push("Sending…");
                uploading(&message.body).then(|| {
                    div().child(
                        Button::new(
                            SharedString::from(format!("cancel-{:?}", key.0)),
                            "Cancel upload",
                        )
                        .variant(Variant::Ghost)
                        .on_click(move |_, _, cx| {
                            send(
                                id,
                                OrgAction::CancelUpload {
                                    conversation: c,
                                    message: key,
                                },
                                cx,
                            )
                        }),
                    )
                })
            }
            Delivery::Read if message.sender == account.me => {
                marks.push("Read");
                None
            }
            Delivery::Sent | Delivery::Read => None,
            Delivery::Failed(why) => Some(
                div()
                    .flex()
                    .items_center()
                    .gap(Space::Tight.px(window, cx))
                    .text_color(cx.theme().colors.danger)
                    .child(why.clone())
                    .child(
                        Button::new(
                            SharedString::from(format!("retry-{:?}", key.0)),
                            "Send again",
                        )
                        .variant(Variant::Secondary)
                        .on_click(move |_, _, cx| {
                            send(
                                id,
                                OrgAction::Retry {
                                    conversation: c,
                                    message: key,
                                },
                                cx,
                            )
                        }),
                    ),
            ),
        };
        let replies = all
            .iter()
            .filter(|m| message.seq != 0 && m.thread == Some(message.seq))
            .count();
        let thread = match (message.thread, replies) {
            (Some(root), _) => Some((root, "In a thread".to_owned())),
            (None, 0) => None,
            (None, 1) => Some((message.seq, "1 reply in thread".to_owned())),
            (None, count) => Some((message.seq, format!("{count} replies in thread"))),
        };
        let thread = thread.map(|(root, words)| {
            if !account.policy.flag(keys::MESSAGES_THREADS) {
                return Text::caption(words).into_any_element();
            }
            let open = OrgAction::OpenAside {
                conversation: c,
                kind: AsideKind::Thread(root),
            };
            div()
                .flex()
                .child(
                    Button::new(SharedString::from(format!("thread-{:?}", key.0)), words)
                        .variant(Variant::Ghost)
                        .on_click(move |_, _, cx| send(id, open.clone(), cx)),
                )
                .into_any_element()
        });
        let heading = (!continues).then(|| {
            div()
                .flex()
                .gap(Space::Tight.px(window, cx))
                .child(Text::body(name.clone()))
                .child(Text::caption(clock(message.sent_at)))
        });
        let gutter = div()
            .flex_none()
            .w(rems(2.))
            .children((!continues).then(|| {
                avatar(
                    &name,
                    sender.and_then(|m| m.avatar.as_ref()),
                    AvatarSize::Small,
                    None,
                )
            }));
        let row = div()
            .flex()
            .gap(Space::Related.px(window, cx))
            .px(Space::Group.px(window, cx))
            .py(Space::Inline.px(window, cx))
            .border_l_2()
            .border_color(if message.mentions_me {
                potato()
            } else {
                parallax::gpui::transparent_black()
            })
            .child(gutter)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .children(heading)
                    .children(quote)
                    .child(body)
                    .children(reactions)
                    .children(thread)
                    .children((!marks.is_empty()).then(|| Text::caption(marks.join(" · "))))
                    .children(failed),
            );
        let actions = menu(account, conversation, message, &cx.weak_entity());
        div()
            .children(separator)
            .child(
                ContextMenu::new(SharedString::from(format!("menu-{:?}", key.0)))
                    .accessibility_label("Message actions")
                    .items(actions)
                    .child(row),
            )
            .into_any_element()
    }

    /// The list's row `row`: what stands above the oldest message, or one message.
    fn line_at(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let state = store::state(cx);
        let Some((account, conversation)) = super::account_in(&state, self.account)
            .and_then(|a| Some((a, super::found(a, self.conversation)?)))
        else {
            return div().into_any_element();
        };
        let timeline = self.feed.shown.clone();
        match row.checked_sub(HEAD) {
            None => {
                let (id, c) = (account.id, conversation.id);
                let older = match timeline.older {
                    Older::None => None,
                    Older::Loading => Some(Spinner::new("older").into_any_element()),
                    Older::Available => Some(
                        Button::new("older", "Load older messages")
                            .variant(Variant::Ghost)
                            .on_click(move |_, _, cx| send(id, OrgAction::LoadOlder(c), cx))
                            .into_any_element(),
                    ),
                };
                let missed = (timeline.older == Older::None && conversation.missed_history)
                    .then(|| note(MISSED));
                div()
                    .flex()
                    .justify_center()
                    .children(older)
                    .children(missed)
                    .into_any_element()
            }
            Some(at) if at < timeline.messages.len() => {
                self.message(account, conversation, &timeline.messages, at, window, cx)
            }
            Some(_) => div().into_any_element(),
        }
    }

    pub(super) fn messages(
        &self,
        account: &Account,
        conversation: &Conversation,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let area = |inner: AnyElement| div().flex_1().min_h_0().child(inner).into_any_element();
        let empty = |title: &'static str, hint: &'static str| {
            area(empty_state(title, hint, window, cx).into_any_element())
        };
        if conversation.membership == Membership::NotJoined {
            return empty("You haven't joined", "Join the channel to read it.");
        }
        let Some(timeline) = account.timelines.get(&conversation.id) else {
            return match account.connection {
                Connection::Online | Connection::Connecting => area(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Spinner::new("loading"))
                        .into_any_element(),
                ),
                Connection::Offline | Connection::Waiting | Connection::Refused { .. } => empty(
                    "Couldn't load messages",
                    "They load when the org is connected again.",
                ),
            };
        };
        if timeline.messages.is_empty() && timeline.older == Older::None {
            return match conversation.missed_history {
                true => empty(MISSED, "What is said from now on shows here."),
                false => empty("No messages yet", "Say something."),
            };
        }
        let below = (!self.feed.list.is_following_tail()).then(|| {
            let words = match self.feed.unseen {
                0 => "Latest messages ↓".to_owned(),
                1 => "1 new message ↓".to_owned(),
                count => format!("{count} new messages ↓"),
            };
            div().flex().justify_center().child(
                Button::new("latest", words)
                    .variant(Variant::Secondary)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.feed.follow();
                        this.changed(window, cx);
                    })),
            )
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                list(self.feed.list.clone(), cx.processor(Self::line_at))
                    .flex_1()
                    .min_h_0(),
            )
            .children(below)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oniontato_client_core::state::CallEnd;

    #[test]
    fn a_calls_line_says_why_it_ended() {
        let ended = CallOutcome::Ended {
            duration_ms: 754_000,
        };
        let rows = [
            (ended, CallEnd::HungUp, "video call, 12:34"),
            (
                ended,
                CallEnd::Declined,
                "video call, 12:34 · The call was declined.",
            ),
            (
                CallOutcome::Missed,
                CallEnd::NoAnswer,
                "Missed video call · Nobody answered.",
            ),
        ];
        for (outcome, end, words) in rows {
            let body = Body::Call {
                video: true,
                outcome,
                end,
            };
            assert_eq!(line(&body), words);
        }
    }
}
