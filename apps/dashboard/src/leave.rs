//! Before the server is stopped or restarted: who would be cut off, and whether to wait for them. Counts only.

use parallax::prelude::*;

use crate::{
    dashboard::Dashboard,
    pages::{button, muted, text},
    server::{Host, Link, LinkEvent, Then},
};

/// What was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    Stop(Then),
    /// The dashboard goes, and the server it keeps with it.
    Quit,
}

/// Where an [`Ending`] is on its way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Leave {
    #[default]
    Stay,
    Asking(Ending),
    WhenDone(Ending),
}

#[derive(Clone, Copy, Debug)]
pub enum Choice {
    Ask(Ending),
    Now,
    Later,
    Cancel,
    /// The server was looked at again.
    Seen,
    /// The server is gone.
    Gone,
}

impl Leave {
    /// Every transition. `busy` says somebody would be cut off; what comes back is done now.
    pub fn on(self, choice: Choice, busy: bool) -> (Self, Option<Ending>) {
        use Choice::*;
        match (self, choice) {
            (_, Ask(ending)) if busy => (Self::Asking(ending), None),
            (_, Ask(ending)) => (Self::Stay, Some(ending)),
            (Self::Asking(ending), Now) => (Self::Stay, Some(ending)),
            (Self::Asking(ending), Later) | (Self::WhenDone(ending), Seen) if busy => {
                (Self::WhenDone(ending), None)
            }
            (Self::Asking(ending), Later) | (Self::WhenDone(ending), Seen) => {
                (Self::Stay, Some(ending))
            }
            (_, Cancel) => (Self::Stay, None),
            // Nothing is left to stop, and what waited to quit need wait no longer.
            (Self::WhenDone(Ending::Quit), Gone) => (Self::Stay, Some(Ending::Quit)),
            (_, Gone) => (Self::Stay, None),
            (Self::Stay | Self::WhenDone(_), Now | Later)
            | (Self::Stay | Self::Asking(_), Seen) => (self, None),
        }
    }
}

/// "3 people are in a call, 1 file is being sent", or None when nobody would be cut off.
fn cut_off(people: u32, files: u32) -> Option<String> {
    let calls = match people {
        0 => None,
        1 => Some("1 person is in a call".to_owned()),
        _ => Some(format!("{people} people are in a call")),
    };
    let sent = match files {
        0 => None,
        1 => Some("1 file is being sent".to_owned()),
        _ => Some(format!("{files} files are being sent")),
    };
    let said: Vec<String> = calls.into_iter().chain(sent).collect();
    Some(said.join(", ")).filter(|said| !said.is_empty())
}

impl Dashboard {
    /// Who a stop would cut off: only a server kept here is stopped from here.
    fn busy(&self) -> Option<String> {
        match &self.link {
            Link::Up {
                host: Host::Child { .. },
                seen,
            } => cut_off(seen.status.people_in_calls, seen.status.files_moving),
            _ => None,
        }
    }

    pub fn leave(&mut self, choice: Choice, cx: &mut Context<Self>) {
        let (leave, now) = self.leaving.on(choice, self.busy().is_some());
        self.leaving = leave;
        match now {
            Some(Ending::Stop(then)) => self.send(LinkEvent::Stop(then), cx),
            Some(Ending::Quit) => cx.quit(),
            None => cx.notify(),
        }
    }

    /// The question, while it is open.
    pub(crate) fn question(&self, ending: Ending, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let title = match ending {
            Ending::Stop(Then::StartAgain) => "Restart the server?",
            Ending::Stop(Then::Nothing) => "Stop the server?",
            Ending::Quit => "Quit and stop the server?",
        };
        let who = self.busy();
        let later = match &who {
            Some(who) if who.contains("call") => "When the calls end",
            _ => "When the files are sent",
        };
        let choose = |id, label, choice: Choice, cx: &mut Context<Self>| {
            button(id, label, cx, move |this, cx| this.leave(choice, cx))
        };
        vec![
            text(title),
            muted(who.map_or_else(
                || "Nobody would be cut off now.".to_owned(),
                |who| format!("{who}."),
            )),
            choose("leave-now", "Now", Choice::Now, cx),
            choose("leave-later", later, Choice::Later, cx),
            choose("leave-cancel", "Cancel", Choice::Cancel, cx),
        ]
    }

    /// What waits, and the way to call it off.
    pub(crate) fn waiting(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Leave::WhenDone(ending) = self.leaving else {
            return Vec::new();
        };
        let what = match ending {
            Ending::Stop(Then::StartAgain) => "restarts",
            Ending::Stop(Then::Nothing) => "stops",
            Ending::Quit => "stops, and this app quits,",
        };
        let who = self.busy().unwrap_or_default();
        vec![
            text(format!(
                "The server {what} when nobody would be cut off. Now: {who}."
            )),
            button("leave-cancel", "Don't stop", cx, |this, cx| {
                this.leave(Choice::Cancel, cx)
            }),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_would_be_cut_off_is_counted_in_words() {
        for (people, files, said) in [
            (0, 0, None),
            (1, 0, Some("1 person is in a call")),
            (3, 1, Some("3 people are in a call, 1 file is being sent")),
            (0, 2, Some("2 files are being sent")),
        ] {
            assert_eq!(cut_off(people, files).as_deref(), said);
        }
    }

    #[test]
    fn every_way_a_stop_goes() {
        use Choice::*;
        use Leave::{Asking, Stay, WhenDone};
        let stop = Ending::Stop(Then::Nothing);
        let restart = Ending::Stop(Then::StartAgain);
        let quit = Ending::Quit;
        for (from, choice, busy, to, done) in [
            (Stay, Ask(stop), false, Stay, Some(stop)),
            (Stay, Ask(stop), true, Asking(stop), None),
            (WhenDone(stop), Ask(restart), true, Asking(restart), None),
            (Asking(stop), Ask(quit), false, Stay, Some(quit)),
            (Asking(stop), Now, true, Stay, Some(stop)),
            (Asking(stop), Later, true, WhenDone(stop), None),
            (Asking(stop), Later, false, Stay, Some(stop)),
            (Asking(stop), Cancel, true, Stay, None),
            (Asking(stop), Seen, false, Asking(stop), None),
            (Asking(quit), Gone, false, Stay, None),
            (WhenDone(restart), Seen, true, WhenDone(restart), None),
            (WhenDone(restart), Seen, false, Stay, Some(restart)),
            (WhenDone(stop), Cancel, true, Stay, None),
            (WhenDone(stop), Gone, false, Stay, None),
            (WhenDone(quit), Gone, false, Stay, Some(quit)),
            (WhenDone(stop), Now, true, WhenDone(stop), None),
            (Stay, Now, true, Stay, None),
            (Stay, Later, false, Stay, None),
            (Stay, Seen, false, Stay, None),
            (Stay, Cancel, false, Stay, None),
            (Stay, Gone, false, Stay, None),
        ] {
            assert_eq!(
                from.on(choice, busy),
                (to, done),
                "{from:?} {choice:?} {busy}"
            );
        }
    }
}
