//! What a message may do under an org's settings. The sender's app asks before sending, every reader's app before
//! acting on it, and the server where it can read the message.

use oniontato_protocol::{Content, Role, content::Body};

use crate::{HOUR_MS, Policy, keys};

/// One message, edit, deletion or reaction, and what the settings look at.
#[derive(Clone, Copy, Debug)]
pub struct Said<'a> {
    pub content: &'a Content,
    pub role: Role,
    /// How long its author has been a member.
    pub member_for_ms: i64,
    /// For an edit or a deletion: how old the message it names is.
    pub age_ms: i64,
    /// In a server-readable channel.
    pub readable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub key: &'static str,
    /// A whole sentence, safe to show.
    pub message: &'static str,
}

fn has_link(text: &str) -> bool {
    text.split_whitespace()
        .any(|word| word.contains("://") || word.to_lowercase().contains("www."))
}

impl Policy {
    /// The disappearing timer in force where people chose `chosen` (0: none).
    pub fn timer(&self, chosen: i64) -> i64 {
        let chosen = match (self.text(keys::MESSAGES_DISAPPEARING).as_str(), chosen) {
            ("off", _) => return 0,
            ("forced", ..=0) => self.number(keys::MESSAGES_DISAPPEAR_DEFAULT_MS),
            (_, ..=0) => return 0,
            (_, chosen) => chosen,
        };
        let (shortest, longest) = (
            self.number(keys::MESSAGES_DISAPPEAR_MIN_MS),
            self.number(keys::MESSAGES_DISAPPEAR_MAX_MS),
        );
        chosen.min(longest).max(shortest)
    }

    /// Whether the limits for new members still hold for someone.
    pub fn is_new(&self, role: Role, member_for_ms: i64) -> bool {
        role < Role::Moderator
            && member_for_ms < self.number(keys::MODERATION_NEW_MEMBER_LIMITS_HOURS) * HOUR_MS
    }

    /// Whether `text` holds a blocked word, as a word of its own and in any case.
    fn blocks(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        self.list(keys::MESSAGES_BLOCKED_WORDS)
            .iter()
            .map(|word| word.to_lowercase())
            .any(|word| {
                text.match_indices(&word).any(|(at, found)| {
                    let before = text[..at].chars().next_back();
                    let after = text[at + found.len()..].chars().next();
                    ![before, after]
                        .into_iter()
                        .flatten()
                        .any(char::is_alphanumeric)
                })
            })
    }

    /// The first setting that forbids it. Every rule about what a message holds is a row here.
    pub fn refuses(&self, said: Said<'_>) -> Option<Refusal> {
        let (mut text, mut files) = ("", false);
        let (mut reply, mut thread, mut forwarded) = (false, false, false);
        let (mut edit, mut delete, mut reaction, mut timed) = (false, false, false, false);
        match &said.content.body {
            Some(Body::Text(t)) => {
                (text, files, timed) = (&t.text, !t.attachments.is_empty(), true);
                (reply, thread, forwarded) = (
                    t.reply_to_seq.is_some(),
                    t.thread_seq.is_some(),
                    t.forwarded,
                );
            }
            Some(Body::Edit(e)) => (text, edit) = (&e.text, true),
            Some(Body::Delete(_)) => delete = true,
            // Taking one back is always fine.
            Some(Body::Reaction(r)) => reaction = !r.remove,
            Some(Body::Call(_)) => timed = true,
            Some(Body::Receipt(_)) | None => {}
        }
        let off = |key| !self.flag(key);
        let late = |key| {
            self.limit(key)
                .is_some_and(|most| said.age_ms > most.cast_signed())
        };
        let new = self.is_new(said.role, said.member_for_ms);
        let size = i64::try_from(text.len()).unwrap_or(i64::MAX);
        let timer = said.content.disappear_after_ms;
        [
            (
                size > self.number(keys::MESSAGES_MAX_BYTES),
                keys::MESSAGES_MAX_BYTES,
                "This message is too large.",
            ),
            (
                edit && off(keys::MESSAGES_EDITING),
                keys::MESSAGES_EDITING,
                "Editing is turned off in this org.",
            ),
            (
                edit && late(keys::MESSAGES_EDIT_WINDOW_MS),
                keys::MESSAGES_EDIT_WINDOW_MS,
                "It is too late to edit this message.",
            ),
            (
                delete && off(keys::MESSAGES_DELETING),
                keys::MESSAGES_DELETING,
                "Deleting is turned off in this org.",
            ),
            (
                delete && late(keys::MESSAGES_DELETE_WINDOW_MS),
                keys::MESSAGES_DELETE_WINDOW_MS,
                "It is too late to delete this message.",
            ),
            (
                reaction && off(keys::MESSAGES_REACTIONS),
                keys::MESSAGES_REACTIONS,
                "Reactions are turned off in this org.",
            ),
            (
                reply && off(keys::MESSAGES_REPLIES),
                keys::MESSAGES_REPLIES,
                "Replies are turned off in this org.",
            ),
            (
                thread && off(keys::MESSAGES_THREADS),
                keys::MESSAGES_THREADS,
                "Threads are turned off in this org.",
            ),
            (
                forwarded && off(keys::MESSAGES_FORWARDING),
                keys::MESSAGES_FORWARDING,
                "Forwarding is turned off in this org.",
            ),
            (
                new && files,
                keys::MODERATION_NEW_MEMBER_LIMITS_HOURS,
                "New members can't post files yet.",
            ),
            (
                new && has_link(text),
                keys::MODERATION_NEW_MEMBER_LIMITS_HOURS,
                "New members can't post links yet.",
            ),
            (
                said.readable && self.blocks(text),
                keys::MESSAGES_BLOCKED_WORDS,
                "This message has a word that this org blocks.",
            ),
            (
                timed && self.timer(timer) != timer,
                keys::MESSAGES_DISAPPEARING,
                "This org doesn't allow that disappearing timer.",
            ),
        ]
        .into_iter()
        .find(|(broken, ..)| *broken)
        .map(|(_, key, message)| Refusal { key, message })
    }
}
