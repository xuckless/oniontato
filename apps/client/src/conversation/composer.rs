//! Where messages are written: what is answered or edited, attached files, who is typing, and why one can't write.

use oniontato_client_core::{
    action::OrgAction,
    state::{Account, Connection, Conversation, ConversationKind, Membership, Role},
};
use oniontato_policy::keys;
use oniontato_ui_kit::{
    note,
    text::{READABLE_WARNING, bytes},
};
use parallax::{
    gpui::PathPromptOptions,
    prelude::*,
    widgets::{Space, Text, button::elastic::Variant, generic::Button},
};

use super::{Composing, ConversationPane, blocked_direct, header::key_changed, name_of, send};
use crate::{shell::pages::confirmed_button, store};

/// Why this person can't write here, if they can't.
pub(super) fn blocked(account: &Account, conversation: &Conversation) -> Option<&'static str> {
    let rules = [
        (
            blocked_direct(account, conversation),
            "You blocked this person. Unblock them in their profile to write.",
        ),
        (
            matches!(account.connection, Connection::Refused { .. }),
            "This org refused the connection, so nothing can be sent.",
        ),
        (
            conversation.membership == Membership::WaitingForKeys,
            "Waiting for keys: a member's device has to add this one before you can write.",
        ),
        (
            conversation.announcement && conversation.my_role < Role::Moderator,
            "Only moderators can post here.",
        ),
        (
            key_changed(account, conversation)
                && account.policy.text(keys::SECURITY_KEY_CHANGE) == "block",
            "Sending is stopped until you verify their new key.",
        ),
    ];
    rules
        .into_iter()
        .find_map(|(applies, why)| applies.then_some(why))
}

impl ConversationPane {
    pub(super) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = store::state(cx);
        let Some(account) = super::account_in(&state, self.account) else {
            return;
        };
        let Some(conversation) = super::found(account, self.conversation) else {
            return;
        };
        if conversation.membership != Membership::Joined || blocked(account, conversation).is_some()
        {
            return;
        }
        let text = self.field.read(cx).text().trim().to_owned();
        if let Some(most) = account.policy.limit(keys::MESSAGES_MAX_BYTES)
            && text.len() as u64 > most
        {
            self.problem = Some(format!("Too long: the most here is {}.", bytes(most)).into());
            return cx.notify();
        }
        let conversation = self.conversation;
        let reply_to = match self.composing {
            Composing::Edit { message } => {
                if !text.is_empty() {
                    send(
                        self.account,
                        OrgAction::Edit {
                            conversation,
                            message,
                            text,
                        },
                        cx,
                    );
                    self.compose(Composing::New, "", window, cx);
                }
                return;
            }
            Composing::Reply { seq, .. } => Some(seq),
            Composing::New => None,
        };
        if text.is_empty() && self.files.is_empty() {
            return;
        }
        let files = std::mem::take(&mut self.files);
        send(
            self.account,
            OrgAction::Send {
                conversation,
                text,
                reply_to,
                files,
            },
            cx,
        );
        send(
            self.account,
            OrgAction::SetDraft {
                conversation,
                text: String::new(),
            },
            cx,
        );
        self.field
            .update(cx, |field, cx| field.set_text("", window, cx));
        self.compose(Composing::New, "", window, cx);
    }

    fn attach(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            starting_directory: None,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let failed = match picked.await {
                Ok(Ok(paths)) => {
                    let added = this.update(cx, |this, cx| {
                        this.files.extend(paths.into_iter().flatten());
                        cx.notify();
                    });
                    return added.unwrap_or_default();
                }
                Ok(Err(error)) => error.to_string(),
                Err(error) => error.to_string(),
            };
            this.update(cx, |this, cx| {
                this.problem = Some(format!("Couldn't open the file picker: {failed}").into());
                cx.notify();
            })
            .unwrap_or_default();
        })
        .detach();
    }

    pub(super) fn composer(
        &self,
        account: &Account,
        conversation: &Conversation,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let (id, c) = (account.id, conversation.id);
        let frame = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(Space::Inline.px(window, cx))
            .p(Space::Related.px(window, cx))
            .border_t_1()
            .border_color(cx.theme().colors.border);
        if conversation.membership == Membership::NotJoined {
            return frame.child(
                Button::new("join", "Join channel")
                    .variant(Variant::Primary)
                    .on_click(move |_, _, cx| send(id, OrgAction::JoinChannel(c), cx)),
            );
        }
        if conversation.membership == Membership::Gone {
            return frame
                .child(note(
                    "The server no longer has this conversation. You can still read it here.",
                ))
                .child(confirmed_button(
                    "delete-copy",
                    "Delete from this device",
                    format!("Delete {} from this device?", conversation.title),
                    id,
                    OrgAction::DeleteConversation(c),
                ));
        }
        if let Some(why) = blocked(account, conversation) {
            return frame.child(note(why));
        }
        let shows_typing = account.policy.flag(keys::MESSAGES_TYPING_INDICATORS);
        let typing: Vec<_> = conversation
            .typing
            .iter()
            .filter(|_| shows_typing)
            .map(|user| name_of(account, *user))
            .collect();
        let typing = match typing.as_slice() {
            [] => None,
            [one] => Some(format!("{one} is typing…")),
            [one, two] => Some(format!("{one} and {two} are typing…")),
            _ => Some("Several people are typing…".to_owned()),
        };
        let mode: Option<SharedString> = match &self.composing {
            Composing::New => None,
            Composing::Reply { to, .. } => Some(format!("Replying to {to}").into()),
            Composing::Edit { .. } => Some("Editing your message".into()),
        };
        let mode = mode.map(|mode| {
            div()
                .flex()
                .items_center()
                .child(div().flex_1().child(Text::caption(mode)))
                .child(
                    Button::new("cancel-compose", "Cancel")
                        .variant(Variant::Ghost)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.compose(Composing::New, "", window, cx)
                        })),
                )
        });
        let attached = self.files.iter().enumerate().map(|(at, path)| {
            let name = path
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            Button::new(("attached", at), format!("{name} ×"))
                .variant(Variant::Secondary)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if at < this.files.len() {
                        this.files.remove(at);
                        cx.notify();
                    }
                }))
        });
        // An edit changes the text only.
        let attach = (account.policy.flag(keys::FILES_ENABLED)
            && !matches!(self.composing, Composing::Edit { .. }))
        .then(|| {
            Button::new("attach", "Attach")
                .variant(Variant::Ghost)
                .on_click(cx.listener(|this, _, _, cx| this.attach(cx)))
        });
        let unreached = conversation.unreached.then(|| {
            let other = conversation
                .members
                .iter()
                .find(|member| **member != account.me)
                .filter(|_| conversation.kind == ConversationKind::Direct)
                .map(|member| name_of(account, *member));
            note(match other {
                Some(name) => format!("Messages wait until {name} has been online once."),
                None => "Messages wait until another member has been online once.".to_owned(),
            })
        });
        frame
            .children(conversation.server_readable.then(|| note(READABLE_WARNING)))
            .children(unreached)
            .children(typing.map(Text::caption))
            .children(mode)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(Space::Inline.px(window, cx))
                    .children(attached),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(Space::Tight.px(window, cx))
                    .children(attach)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .capture_action(cx.listener(Self::up))
                            .child(self.field.clone()),
                    )
                    .child(
                        Button::new("send", "Send")
                            .variant(Variant::Primary)
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
            )
            .children(
                self.problem
                    .clone()
                    .map(|problem| div().text_color(cx.theme().colors.danger).child(problem)),
            )
    }
}
