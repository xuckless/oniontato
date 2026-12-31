//! Which messages the list draws and where it is scrolled. It follows new messages only while its end is in view;
//! older ones loading above, and new ones arriving while someone reads further up, leave what they read in place.

use std::sync::Arc;

use oniontato_client_core::{
    Id,
    state::{Message, Timeline},
};
use parallax::{
    gpui::{FollowMode, ListAlignment, ListOffset, ListState},
    prelude::*,
};

/// How far outside the view rows are laid out ahead.
const OVERDRAW: f32 = 400.;

/// The list's first row is what stands above the oldest message; message `i` is row `i + HEAD`.
pub(super) const HEAD: usize = 1;

pub(super) struct Feed {
    pub list: ListState,
    /// What the list's rows were made from.
    pub shown: Arc<Timeline>,
    /// Messages of others that arrived below while the end was out of view.
    pub unseen: usize,
}

impl Feed {
    pub fn new() -> Self {
        let list = ListState::new(HEAD, ListAlignment::Bottom, px(OVERDRAW));
        list.set_follow_mode(FollowMode::Tail);
        Self {
            list,
            shown: Arc::default(),
            unseen: 0,
        }
    }

    /// Takes a new timeline, changing only the rows that differ so the scroll position holds.
    pub fn take(&mut self, next: Arc<Timeline>, me: Id) {
        if Arc::ptr_eq(&self.shown, &next) {
            return;
        }
        let old = std::mem::replace(&mut self.shown, next);
        let (old, new) = (&old.messages, &self.shown.messages);
        let same = |(a, b): &(&Message, &Message)| a.key == b.key;
        let start = old.iter().zip(new).take_while(same).count();
        let end = old[start..]
            .iter()
            .rev()
            .zip(new[start..].iter().rev())
            .take_while(same)
            .count();
        let top = self.list.logical_scroll_top();
        let following = self.list.is_following_tail();
        self.list.splice(
            HEAD + start..HEAD + old.len() - end,
            new.len() - start - end,
        );
        // Edits, reactions and a neighbour's day line change a row's height.
        self.list.remeasure_items(0..HEAD + new.len());

        let arrived = |m: &&Message| {
            old.last().is_some_and(|last| m.sent_at >= last.sent_at)
                && !old.iter().any(|o| o.key == m.key)
        };
        let arrived: Vec<_> = new.iter().filter(arrived).collect();
        if arrived.iter().any(|m| m.sender == me) {
            self.follow();
        } else if !following {
            self.unseen += arrived.len();
            // Hold the first message in view that is still there, wherever it now is: rows change above and below
            // it in the same update.
            let seen = top.item_ix.saturating_sub(HEAD).min(old.len());
            let held = old[seen..].iter().enumerate().find_map(|(skipped, o)| {
                let now = new.iter().position(|m| m.key == o.key)?;
                Some((skipped, now))
            });
            if let Some((skipped, now)) = held {
                // The row above the oldest message stays in view by itself, unless older ones came in under it.
                if top.item_ix >= HEAD || now > 0 {
                    let offset = match top.item_ix >= HEAD && skipped == 0 {
                        true => top.offset_in_item,
                        false => px(0.),
                    };
                    self.list.scroll_to(ListOffset {
                        item_ix: HEAD + now,
                        offset_in_item: offset,
                    });
                }
            }
        }
    }

    /// Puts message `at` at the top of the view, where the person stays until they go to the end.
    pub fn show(&mut self, at: usize) {
        self.list.scroll_to(ListOffset {
            item_ix: HEAD + at,
            offset_in_item: px(0.),
        });
    }

    /// Goes to the newest message and stays with it.
    pub fn follow(&mut self) {
        self.list.set_follow_mode(FollowMode::Tail);
        self.unseen = 0;
    }
}
