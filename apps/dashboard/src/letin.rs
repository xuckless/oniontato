//! "Let people in": from nothing to a link someone can join by. One click starts the server if need be, opens the way
//! in (for people anywhere the router's port, or the free tunnel where the router gives none), waits until it stands, makes the org if there is none and shows the invites. Every step is a row of
//! [`Setup::on`]; what fails can be tried again, and never makes a second org.

use oniontato_admin_api::{
    Ack, ApiError, CreatedInvite, CreatedOrg, NewInvite, NewOrg, Orgs, Role, RouterStatus, Status,
    Tunnel, TunnelStatus, WayChoice, router_status, tunnel_status::State, way_choice::Way,
};
use oniontato_protocol::invite;
use oniontato_ui_kit::choice;
use parallax::{
    prelude::*,
    widgets::{
        Spinner,
        button::elastic::Variant,
        generic::{Button, Select, Switch},
    },
};
use reqwest::Method;

use crate::{
    api::{Answer, Api},
    dashboard::{Dashboard, Shown},
    pages::{button, copy, link, mono, muted, text},
    server::Link,
};

/// Who will be let in, and so which way is opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Anywhere,
    ThisComputer,
    Own,
    /// Anywhere, at an address that stays.
    OneAddress,
    /// The free tunnel outright, offered when the router's port can't be checked.
    Tunnel,
}

/// The choices of "Who will join?", the first chosen beforehand, and what to know before choosing.
const WHO: [(Who, &str, &[&str]); 3] = [
    (
        Who::Anywhere,
        "People anywhere",
        &[
            "Oniontato asks your router to open a port for the server. Invited people can then see your home's internet address.",
            "If the router doesn't, it runs a free Cloudflare quick tunnel instead: no account, and the program is downloaded from Cloudflare the first time. Its terms apply: https://www.cloudflare.com/website-terms/",
            "With the tunnel, Cloudflare ends the connection's encryption, so it can see who connects from where and when, sizes, names, topics, profiles, everything in server-readable channels, invite codes and session tokens. It can't read end-to-end encrypted content.",
            "With the tunnel, calls may not connect, and the address changes when the server restarts.",
        ],
    ),
    (
        Who::ThisComputer,
        "Only this computer",
        &[
            "The invite works only on this computer: the server answers no other. For anyone else, choose People anywhere.",
        ],
    ),
    (
        Who::Own,
        "I have my own address",
        &[
            "The https address of your own domain, tunnel or proxy, leading to this server. Whoever runs what is in front of the server may see what passes.",
        ],
    ),
];

const KEEP_ONE_ADDRESS: &str = "Or keep one address with Tailscale Funnel: it stays the same, and only this computer can read what passes. It needs Tailscale, signed in.";
const CHANGED: &str = "The address changed. People who were away need this new link.";
const FOUND: &str =
    "The address changed. People find the server again by themselves; no new link is needed.";
const KEEP_INVITES: &str = "Keep invites working when the address changes";
const KEEP_INVITES_COST: &str = "Computers in BitTorrent's public network then see this computer's internet address, and so can invited people.";
const INSTEAD: &str = "Using the free tunnel instead.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub who: Who,
    /// The new org's name; unused when there is an org.
    pub org: String,
    /// The hoster's own name, for the message they send with the link. May be empty.
    pub name: String,
    pub origin: String,
    /// What the host chose about being posted in the public directory, where the form asked.
    pub private: Option<bool>,
}

impl Wanted {
    fn way(&self) -> WayChoice {
        let tunnel = |tunnel: Tunnel| Way::Tunnel(tunnel as i32);
        let way = match self.who {
            Who::Anywhere => Way::Anywhere(Ack {}),
            Who::Tunnel => tunnel(Tunnel::Cloudflare),
            Who::OneAddress => tunnel(Tunnel::Tailscale),
            Who::ThisComputer => tunnel(Tunnel::None),
            Who::Own => Way::Origin(self.origin.clone()),
        };
        WayChoice {
            way: Some(way),
            keep_address_private: self.private,
        }
    }

    /// Whether the way asked for is one to make an invite on.
    fn ready(&self, status: &Status) -> bool {
        let online = |t: &TunnelStatus| matches!(t.state, Some(State::Online(_)));
        let tunnelled = || status.tunnel.as_ref().is_some_and(online);
        let opened = || {
            use router_status::State::{Online, Unchecked};
            let router = status
                .router
                .as_ref()
                .and_then(|router| router.state.as_ref());
            matches!(router, Some(Online(_) | Unchecked(_)))
        };
        match self.who {
            Who::Anywhere => opened() || tunnelled(),
            Who::OneAddress | Who::Tunnel => tunnelled(),
            Who::ThisComputer => true,
            Who::Own => {
                // As the server writes it.
                let asked = self.origin.trim().trim_end_matches('/');
                status.led_here.iter().any(|led| led == asked)
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Setup {
    #[default]
    Idle,
    /// Waiting for the server.
    Starting(Wanted),
    /// The way is asked for.
    Choosing(Wanted),
    /// The way is opening, until its address answers.
    Waiting(Wanted),
    /// The org and the invites are being made.
    Making(Wanted),
    Failed(Wanted, String),
}

pub enum Step {
    Submit(Wanted),
    /// Invites for the way that is open already.
    Invite(Wanted),
    Seen(Box<Status>),
    Chosen(Answer<()>),
    /// Without waiting for the address any longer.
    Anyway,
    Made(Answer<()>),
    /// The server ended.
    Lost(String),
    Cancel,
}

/// What a step asks to be done.
#[derive(Debug, PartialEq)]
pub enum Effect {
    Choose(WayChoice),
    Make(Wanted),
    /// Close what the click opened.
    Stop,
}

impl Setup {
    pub fn idle(&self) -> bool {
        *self == Self::Idle
    }

    /// Every transition. What has no row changes nothing.
    pub fn on(self, step: Step) -> (Self, Option<Effect>) {
        use Setup::*;
        let make = |wanted: Wanted| (Making(wanted.clone()), Some(Effect::Make(wanted)));
        match (self, step) {
            (Idle | Failed(..), Step::Submit(wanted)) => (Starting(wanted), None),
            (Idle, Step::Invite(wanted)) => make(wanted),
            (Starting(wanted), Step::Seen(_)) => {
                let way = wanted.way();
                (Choosing(wanted), Some(Effect::Choose(way)))
            }
            (Choosing(wanted), Step::Chosen(Ok(()))) => (Waiting(wanted), None),
            (Choosing(wanted), Step::Chosen(Err(problem))) => (Failed(wanted, problem), None),
            (Waiting(wanted), Step::Seen(status)) if wanted.ready(&status) => make(wanted),
            (Waiting(wanted), Step::Anyway) => make(wanted),
            (Making(_), Step::Made(Ok(()))) => (Idle, None),
            (Making(wanted), Step::Made(Err(problem))) => (Failed(wanted, problem), None),
            (
                Starting(wanted) | Choosing(wanted) | Waiting(wanted) | Making(wanted),
                Step::Lost(problem),
            ) => (Failed(wanted, problem), None),
            (Choosing(_) | Waiting(_), Step::Cancel) => (Idle, Some(Effect::Stop)),
            (Starting(_) | Failed(..), Step::Cancel) => (Idle, None),
            (state, _) => (state, None),
        }
    }
}

/// What was made, to be shown until the person moves on.
pub struct Invites {
    org: String,
    /// For the hoster, while the org has nobody.
    pub(crate) owner: Option<CreatedInvite>,
    pub(crate) others: CreatedInvite,
    from: String,
}

/// The org's permanent short name, from its name.
fn short_name(name: &str) -> String {
    let words = name
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let short = words[..words.len().min(32)].trim_end_matches('-');
    if short.len() < 2 {
        "org".to_owned()
    } else {
        short.to_owned()
    }
}

/// Makes what is missing: the org only when there is none, the owner's invite only while it has nobody.
fn make(api: &Api, org: Option<&str>, wanted: &Wanted) -> Answer<Invites> {
    let said = |refused: ApiError| refused.message;
    let invite = |slug: &str, new: NewInvite| {
        api.call::<CreatedInvite>(Method::POST, &format!("orgs/{slug}/invites"), Some(&new))
            .map_err(said)
    };
    let orgs = api.get::<Orgs>("orgs")?.orgs;
    let there = orgs
        .iter()
        .find(|o| Some(o.slug.as_str()) == org)
        .or_else(|| orgs.first());
    let (slug, name, owner) = match there {
        Some(there) => {
            let owner = NewInvite {
                ttl_hours: None,
                uses: Some(1),
                role: Some(Role::Owner as i32),
            };
            let owner = (there.members == 0)
                .then(|| invite(&there.slug, owner))
                .transpose()?;
            (there.slug.clone(), there.name.clone(), owner)
        }
        None => {
            let new = NewOrg {
                slug: short_name(&wanted.org),
                name: wanted.org.clone(),
                description: String::new(),
            };
            let made: CreatedOrg = api.call(Method::POST, "orgs", Some(&new)).map_err(said)?;
            (new.slug, new.name, made.owner_invite)
        }
    };
    Ok(Invites {
        others: invite(&slug, NewInvite::default())?,
        org: name,
        owner,
        from: wanted.name.clone(),
    })
}

/// One invite: what it is for, then the link.
fn one(
    title: &'static str,
    id: &'static str,
    made: &CreatedInvite,
) -> impl Iterator<Item = AnyElement> {
    std::iter::once(text(title)).chain(link(id, &made.link))
}

impl Invites {
    pub(crate) fn view(&self) -> Vec<AnyElement> {
        let mut shown = vec![text("Copy these now: a link isn't shown again.")];
        shown.extend(self.others.warning.clone().map(text));
        if let Some(owner) = &self.owner {
            let title = "Your invite: open it in the Oniontato app to own the org";
            shown.extend(one(title, "copy-own", owner));
        }
        shown.extend(one(
            "An invite for someone else",
            "copy-other",
            &self.others,
        ));
        let who = match self.from.as_str() {
            "" => "You're invited".to_owned(),
            from => format!("{from} invites you"),
        };
        // The web form works for somebody who doesn't have the app yet.
        let link = invite::web(&self.others.link).filter(|_| invite::SITE_IS_UP);
        let message = format!(
            "{who} to join {} on Oniontato. Open this link:\n{}",
            self.org,
            link.unwrap_or_else(|| self.others.link.clone())
        );
        shown.push(copy("copy-message", "Copy as a message", message));
        shown
    }
}

/// What a tunnel is called.
fn called(tunnel: Tunnel) -> &'static str {
    match tunnel {
        Tunnel::None => "No tunnel",
        Tunnel::Cloudflare => "Cloudflare quick tunnel",
        Tunnel::Tailscale => "Tailscale Funnel",
    }
}

/// Where the tunnel stands, in words.
fn standing(tunnel: &TunnelStatus) -> String {
    match &tunnel.state {
        Some(State::Off(_)) | None => "Off".to_owned(),
        Some(State::Starting(_)) => {
            "Opening. The first time, the program is downloaded.".to_owned()
        }
        Some(State::Online(_)) => "Online. Tested from this computer.".to_owned(),
        Some(State::Problem(problem)) => problem.clone(),
        Some(State::Visit(page)) => format!("Open this page to allow it, then wait: {page}"),
    }
}

/// Where the router's port stands, in words; nothing when the router isn't the way.
pub(crate) fn router_says(router: &RouterStatus) -> Option<(String, String)> {
    use router_status::State::*;
    let said = |words: &str, address: &str| Some((words.to_owned(), address.to_owned()));
    match router.state.as_ref()? {
        Off(_) => None,
        Asking(_) => said("Asking your router to open a port…", ""),
        Unchecked(address) => said(
            "The router opened the port. Not checked from outside.",
            address,
        ),
        Online(address) => said(
            "Online. Checked from outside, through your router.",
            address,
        ),
        Problem(problem) => said(problem, ""),
    }
}

/// Chooses a way, or none.
fn choose(api: &Api, way: &WayChoice) -> Result<TunnelStatus, ApiError> {
    api.call(Method::PUT, "way", Some(way))
}

impl Dashboard {
    /// Takes one step and does what it asks.
    pub fn let_in(&mut self, step: Step, cx: &mut Context<Self>) {
        let before = self.letin.clone();
        let (next, effect) = std::mem::take(&mut self.letin).on(step);
        self.letin = next;
        if self.letin != before {
            cx.notify();
        }
        let api = match &self.link {
            Link::Up { seen, .. } => seen.api.clone(),
            _ => return,
        };
        match effect {
            None => {}
            Some(Effect::Choose(way)) => {
                let done = cx.background_executor().spawn(async move {
                    choose(&api, &way)
                        .map(drop)
                        .map_err(|refused| refused.message)
                });
                cx.spawn(async move |this, cx| {
                    let done = done.await;
                    // Fails only when the dashboard is gone.
                    let _ = this.update(cx, |this, cx| this.let_in(Step::Chosen(done), cx));
                })
                .detach();
            }
            Some(Effect::Make(wanted)) => {
                let org = self.org().map(|org| org.slug.clone());
                let made = cx
                    .background_executor()
                    .spawn(async move { make(&api, org.as_deref(), &wanted) });
                cx.spawn(async move |this, cx| {
                    let made = made.await;
                    // Fails only when the dashboard is gone.
                    let _ = this.update(cx, |this, cx| {
                        let done = made.map(|invites| {
                            this.shown = Shown::LetIn(Box::new(invites));
                            this.reload(cx);
                        });
                        this.let_in(Step::Made(done), cx);
                    });
                })
                .detach();
            }
            Some(Effect::Stop) => self.stop_tunnel(cx),
        }
    }

    fn stop_tunnel(&mut self, cx: &mut Context<Self>) {
        self.act(
            std::sync::Arc::new(|api| {
                let off = Way::Tunnel(Tunnel::None as i32);
                let none = WayChoice {
                    way: Some(off),
                    keep_address_private: None,
                };
                choose(api, &none)?;
                Ok(Shown::Nothing)
            }),
            cx,
        );
    }

    /// What is typed, as what is wanted.
    fn wanted(&self, who: Who) -> Wanted {
        let asked = matches!(who, Who::Anywhere | Who::OneAddress);
        Wanted {
            private: asked.then(|| self.keeps_private()),
            who,
            org: self.draft("org-name"),
            name: self.draft("your-name"),
            origin: self.draft("own-address"),
        }
    }

    /// The host's choice on the form, or else what the server has.
    fn keeps_private(&self) -> bool {
        let there = matches!(&self.link, Link::Up { seen, .. } if seen.status.address_private);
        let picked = self.picks.get("keep-private");
        picked.map_or(there, |picked| *picked == 1)
    }

    /// Sends the form off, starting the server if it isn't running.
    fn submit(&mut self, wanted: Wanted, cx: &mut Context<Self>) {
        self.notice = None;
        self.shown = Shown::Nothing;
        self.let_in(Step::Submit(wanted), cx);
        match &self.link {
            Link::Off { .. } => self.run_here(cx),
            Link::Up { seen, .. } => {
                let status = Box::new(seen.status.clone());
                self.let_in(Step::Seen(status), cx);
            }
            Link::Connecting { .. } | Link::Crashed { .. } | Link::Stopping { .. } => {}
        }
    }

    /// The one short form: the org's name when there is no org yet, the hoster's, who will join, and one button.
    pub(crate) fn let_in_form(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let new = self.org().is_none();
        let picked = self.picked("who").min(WHO.len() - 1);
        let (who, _, notice) = WHO[picked];
        let mut body = Vec::new();
        if new {
            body.push(self.field("org-name", "Org name", cx));
        }
        body.push(self.field("your-name", "Your name", cx));
        body.push(
            choice(
                Select::new("who", Some(picked), WHO.map(|row| row.1))
                    .label("Who will join?")
                    .on_change(cx.listener(|this, chosen: &Option<usize>, _, cx| {
                        this.picks.insert("who", chosen.unwrap_or(0));
                        cx.notify();
                    })),
            )
            .into_any_element(),
        );
        if who == Who::Own {
            body.push(self.field("own-address", "Your address (https://…)", cx));
        }
        body.extend(notice.iter().map(|line| muted(*line)));
        if who == Who::Anywhere {
            body.push(
                Switch::new("keep-invites", !self.keeps_private())
                    .label(KEEP_INVITES)
                    .on_change(cx.listener(|this, on: &bool, _, cx| {
                        this.picks.insert("keep-private", usize::from(!on));
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            body.push(muted(KEEP_INVITES_COST));
        }
        let nameless = new && self.draft("org-name").is_empty();
        let label = if new {
            "Create and get the invite"
        } else {
            "Let people in"
        };
        let send = |who: Who| {
            cx.listener(move |this: &mut Self, _: &_, _: &mut Window, cx| {
                let wanted = this.wanted(who);
                this.submit(wanted, cx);
            })
        };
        body.push(
            Button::new("let-in", label)
                .disabled(nameless || who == Who::Own && self.draft("own-address").is_empty())
                .on_click(send(who))
                .into_any_element(),
        );
        body.push(muted(KEEP_ONE_ADDRESS));
        body.push(
            Button::new("one-address", "Keep one address")
                .variant(Variant::Ghost)
                .disabled(nameless)
                .on_click(send(Who::OneAddress))
                .into_any_element(),
        );
        body
    }

    /// What is under way, or what failed.
    pub(crate) fn letting_in(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let spinner = || Spinner::new("letting-in").into_any_element();
        let cancel = |label: &'static str, cx: &mut Context<Self>| {
            button("cancel-let-in", label, cx, |this, cx| {
                this.let_in(Step::Cancel, cx)
            })
        };
        let status = match &self.link {
            Link::Up { seen, .. } => Some(&seen.status),
            _ => None,
        };
        let under_way = |words: &'static str, cx: &mut Context<Self>| {
            vec![spinner(), text(words), cancel("Cancel", cx)]
        };
        match &self.letin {
            Setup::Idle => Vec::new(),
            Setup::Starting(_) => under_way("Starting the server…", cx),
            Setup::Choosing(_) => under_way("Opening the way in…", cx),
            Setup::Making(_) => vec![spinner(), text("Making the invite…")],
            Setup::Waiting(wanted) => {
                let tunnel = status.and_then(|status| status.tunnel.as_ref());
                let mut body = vec![spinner()];
                let router = status.and_then(|status| status.router.as_ref());
                let router = router
                    .and_then(router_says)
                    .filter(|_| wanted.who == Who::Anywhere);
                let tunnelling = tunnel.is_some_and(|tunnel| tunnel.chosen() != Tunnel::None);
                if let Some((words, _)) = &router {
                    let instead = if tunnelling { INSTEAD } else { "" };
                    body.push(text(format!("{words} {instead}").trim_end().to_owned()));
                }
                match (wanted.who, tunnel) {
                    // The router is still the way: nothing to say of a tunnel.
                    (Who::Anywhere, _) if router.is_some() && !tunnelling => {}
                    (Who::Anywhere | Who::OneAddress | Who::Tunnel, Some(tunnel)) => {
                        body.push(text(standing(tunnel)));
                        let address = Some(tunnel.address.clone()).filter(|a| !a.is_empty());
                        body.extend(address.map(mono));
                    }
                    _ => body.push(text("Asking your address whether it leads here…")),
                }
                if wanted.who == Who::Own {
                    body.push(muted(
                        "Some home routers don't let a computer reach itself by its public name.",
                    ));
                    body.push(button(
                        "anyway",
                        "Make the invite anyway",
                        cx,
                        |this, cx| this.let_in(Step::Anyway, cx),
                    ));
                }
                body.push(cancel("Cancel", cx));
                body
            }
            Setup::Failed(wanted, problem) => {
                let again = wanted.clone();
                vec![
                    text(problem.clone()),
                    button("again", "Try again", cx, move |this, cx| {
                        this.submit(again.clone(), cx)
                    }),
                    cancel("Back", cx),
                ]
            }
        }
    }

    /// The overview's part on letting people in: the way in use, with what can be done about it, else the form.
    pub(crate) fn way_in(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Link::Up { seen, .. } = &self.link else {
            return Vec::new();
        };
        let status = &seen.status;
        let tunnel = status.tunnel.clone().unwrap_or_default();
        let invite = |cx: &mut Context<Self>| {
            button("new-invite-here", "New invite", cx, |this, cx| {
                // There is nothing to open: the way in is there.
                let wanted = this.wanted(Who::ThisComputer);
                this.shown = Shown::Nothing;
                this.let_in(Step::Invite(wanted), cx);
            })
        };
        let router = status.router.as_ref().and_then(router_says);
        let stop = |cx: &mut Context<Self>| {
            button(
                "stop-tunnel",
                "Stop letting people in",
                cx,
                Self::stop_tunnel,
            )
        };
        let way = |id: &'static str, label: &'static str, who: Who, cx: &mut Context<Self>| {
            button(id, label, cx, move |this, cx| {
                let wanted = this.wanted(who);
                this.submit(wanted, cx);
            })
        };
        if let Some((words, address)) = router.clone().filter(|_| tunnel.chosen() == Tunnel::None) {
            let mut body = vec![text("Way in: your router's port"), text(words)];
            if !address.is_empty() {
                body.push(mono(address));
            }
            if !seen.orgs.is_empty() {
                body.push(invite(cx));
            }
            body.push(stop(cx));
            let unchecked = matches!(
                status
                    .router
                    .as_ref()
                    .and_then(|router| router.state.as_ref()),
                Some(router_status::State::Unchecked(_))
            );
            if unchecked {
                body.push(way(
                    "use-tunnel",
                    "Use the free tunnel instead",
                    Who::Tunnel,
                    cx,
                ));
            }
            return body;
        }
        if tunnel.chosen() == Tunnel::None {
            let mut body = Vec::new();
            let own = status
                .addresses
                .iter()
                .find(|a| !a.starts_with("http://localhost:"));
            if let Some(address) = own.filter(|_| !seen.orgs.is_empty()) {
                body.push(text(format!("People are let in at {address}.")));
                body.push(muted(
                    "An address you run yourself can't be closed from here: remove it in Server settings.",
                ));
                body.push(invite(cx));
            }
            body.extend(self.let_in_form(cx));
            return body;
        }
        let mut body = Vec::new();
        // The tunnel stands in for the router: why, first.
        let standing_in = router.is_some();
        body.extend(router.map(|(words, _)| text(format!("{words} {INSTEAD}"))));
        body.extend([
            text(format!("Way in: {}", called(tunnel.chosen()))),
            text(standing(&tunnel)),
        ]);
        if !tunnel.address.is_empty() {
            body.push(mono(tunnel.address.clone()));
        }
        if tunnel.address_changed {
            let said = if status.address_private {
                CHANGED
            } else {
                FOUND
            };
            body.push(text(said));
        }
        if !seen.orgs.is_empty() {
            body.push(invite(cx));
        }
        body.push(stop(cx));
        if standing_in {
            body.push(way("ask-router", "Ask the router again", Who::Anywhere, cx));
        }
        if tunnel.chosen() == Tunnel::Cloudflare {
            body.push(muted(KEEP_ONE_ADDRESS));
            body.push(way("keep-one", "Keep one address", Who::OneAddress, cx));
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wanted(who: Who) -> Wanted {
        Wanted {
            who,
            org: "The Farm".into(),
            name: "Ann".into(),
            origin: "https://chat.example.org".into(),
            private: None,
        }
    }

    fn status(tunnel: Option<State>, led_here: &[&str]) -> Box<Status> {
        Box::new(Status {
            version: String::new(),
            started_at: 0,
            server_key: String::new(),
            addresses: Vec::new(),
            reach: None,
            online_devices: 0,
            active_calls: 0,
            storage_used: 0,
            disk_free: 0,
            backups: None,
            people_in_calls: 0,
            files_moving: 0,
            worst: None,
            router: None,
            address_private: false,
            tunnel: Some(TunnelStatus {
                chosen: 0,
                state: tunnel,
                address: String::new(),
                address_changed: false,
            }),
            led_here: led_here.iter().map(|led| (*led).to_owned()).collect(),
        })
    }

    #[test]
    fn every_step_has_its_next_state() {
        use Setup::*;
        let w = || wanted(Who::Anywhere);
        let own = || wanted(Who::Own);
        let here = || wanted(Who::ThisComputer);
        let online = || status(Some(State::Online(Ack {})), &[]);
        let opening = || status(Some(State::Starting(Ack {})), &[]);
        let way = Effect::Choose(w().way());
        let routed = |state: router_status::State| {
            let mut status = status(None, &[]);
            status.router = Some(RouterStatus { state: Some(state) });
            status
        };
        let asking = || routed(router_status::State::Asking(Ack {}));
        let problem = || routed(router_status::State::Problem("no".into()));
        let unchecked = || routed(router_status::State::Unchecked("https://x".into()));
        let checked = || routed(router_status::State::Online("https://x".into()));
        let through = || wanted(Who::Tunnel);
        let lost = || Step::Lost("gone".into());
        let failed = |problem: &str| Failed(w(), problem.into());
        let make = |wanted: Wanted| Some(Effect::Make(wanted));
        let stop = Some(Effect::Stop);
        type Row = (Setup, Step, Setup, Option<Effect>);
        let rows: Vec<Row> = vec![
            (Idle, Step::Submit(w()), Starting(w()), None),
            (failed("x"), Step::Submit(w()), Starting(w()), None),
            (Waiting(w()), Step::Submit(own()), Waiting(w()), None),
            (Idle, Step::Invite(w()), Making(w()), make(w())),
            (
                Starting(w()),
                Step::Seen(opening()),
                Choosing(w()),
                Some(way),
            ),
            (Choosing(w()), Step::Chosen(Ok(())), Waiting(w()), None),
            (
                Choosing(w()),
                Step::Chosen(Err("no".into())),
                failed("no"),
                None,
            ),
            (Choosing(w()), Step::Seen(online()), Choosing(w()), None),
            (Waiting(w()), Step::Seen(opening()), Waiting(w()), None),
            (Waiting(w()), Step::Seen(online()), Making(w()), make(w())),
            // The router's port is enough; while it is asked, or gave none, the tunnel is waited for.
            (Waiting(w()), Step::Seen(asking()), Waiting(w()), None),
            (Waiting(w()), Step::Seen(problem()), Waiting(w()), None),
            (
                Waiting(w()),
                Step::Seen(unchecked()),
                Making(w()),
                make(w()),
            ),
            (Waiting(w()), Step::Seen(checked()), Making(w()), make(w())),
            // The tunnel asked for outright waits for the tunnel.
            (
                Waiting(through()),
                Step::Seen(unchecked()),
                Waiting(through()),
                None,
            ),
            (Waiting(own()), Step::Seen(online()), Waiting(own()), None),
            // Another address that passed says nothing of this one.
            (
                Waiting(own()),
                Step::Seen(status(None, &["https://old.example.org"])),
                Waiting(own()),
                None,
            ),
            (
                Waiting(own()),
                Step::Seen(status(None, &["https://chat.example.org"])),
                Making(own()),
                make(own()),
            ),
            (
                Waiting(here()),
                Step::Seen(status(None, &[])),
                Making(here()),
                make(here()),
            ),
            (Waiting(own()), Step::Anyway, Making(own()), make(own())),
            (Making(w()), Step::Seen(online()), Making(w()), None),
            (Making(w()), Step::Made(Ok(())), Idle, None),
            (
                Making(w()),
                Step::Made(Err("full".into())),
                failed("full"),
                None,
            ),
            (Starting(w()), lost(), failed("gone"), None),
            (Choosing(w()), lost(), failed("gone"), None),
            (Waiting(w()), lost(), failed("gone"), None),
            (Making(w()), lost(), failed("gone"), None),
            (Idle, lost(), Idle, None),
            (Starting(w()), Step::Cancel, Idle, None),
            (Choosing(w()), Step::Cancel, Idle, stop),
            (Waiting(w()), Step::Cancel, Idle, Some(Effect::Stop)),
            (failed("x"), Step::Cancel, Idle, None),
            (Making(w()), Step::Cancel, Making(w()), None),
            // An answer that comes after the person gave up changes nothing.
            (Idle, Step::Chosen(Ok(())), Idle, None),
            (Idle, Step::Made(Ok(())), Idle, None),
        ];
        for (at, (from, step, to, effect)) in rows.into_iter().enumerate() {
            assert_eq!(from.on(step), (to, effect), "row {at}");
        }
    }

    #[test]
    fn a_short_name_is_one_the_server_takes() {
        for (name, short) in [
            ("The Farm", "the-farm"),
            ("  Ann's  org!! ", "ann-s-org"),
            ("Ünï", "org"),
            ("x", "org"),
            ("", "org"),
            (
                "a name that is much longer than thirty-two letters",
                "a-name-that-is-much-longer-than",
            ),
        ] {
            assert_eq!(short_name(name), short, "{name}");
        }
    }

    #[test]
    fn each_choice_asks_for_its_way() {
        for (who, way) in [
            (Who::Anywhere, Way::Anywhere(Ack {})),
            (Who::Tunnel, Way::Tunnel(Tunnel::Cloudflare as i32)),
            (Who::OneAddress, Way::Tunnel(Tunnel::Tailscale as i32)),
            (Who::ThisComputer, Way::Tunnel(Tunnel::None as i32)),
            (Who::Own, Way::Origin("https://chat.example.org".into())),
        ] {
            assert_eq!(wanted(who).way().way, Some(way), "{who:?}");
        }
    }
}
