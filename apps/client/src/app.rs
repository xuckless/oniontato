//! Start-up, and the window's one view: band, list and whatever the route shows.

use oniontato_client_core::{
    AccountId, Action, Client, ClientConfig,
    action::OrgAction,
    state::{Connection, KitStep, Lock, OrgPage, Route},
};
use oniontato_ui_kit::{empty_state, note, theme};
use parallax::{
    AppOpened, OpenedBy,
    gpui::{
        AnyView, AnyWindowHandle, AsyncApp, Bounds, FocusHandle, Global, TaskExt as _,
        TitlebarOptions, WindowBounds,
    },
    prelude::*,
    widgets::{button::elastic::Variant, dialog::Modals, generic::Button},
};
use parallax_app_storage::{app_folders, get_secret, set_secret};
use parallax_desktop_app_lifecycle::{
    Error as LifecycleError, SingleInstance, claim_single_instance, register_link_scheme,
    remember_window_bounds, restored_window_bounds,
};

use crate::{
    background,
    call::{self, CallBanner},
    conversation::{self, ConversationPane},
    shell::{
        self, Announcer, KitPanel, ListPane, OpenPalette, PinForm, Run, Welcome, announce,
        pages::{
            AppSettingsPage, DevicesPage, InvitesPage, OrgSettingsPage, PeoplePage, ProfilePage,
            ReportsPage, confirmed_button, withdraw_button,
        },
    },
    store,
};

pub const APP_ID: &str = "com.oniontato.oniontato";
pub const NAME: &str = "Oniontato";
/// Invite links open the app by this.
const SCHEME: &str = "oniontato";
const STORAGE_KEY: &str = "storage-key";
const LIST_WIDTH: f32 = 260.;
/// Under this the window shows one pane.
pub const ONE_PANE: f32 = 700.;

/// Held for the process's life.
struct Instance(#[allow(dead_code, reason = "dropping it gives up the claim")] SingleInstance);

impl Global for Instance {}

/// The app's window, while there is one; there may be a call's window beside it.
struct MainWindow(AnyWindowHandle);

impl Global for MainWindow {}

fn main_window(cx: &App) -> Option<AnyWindowHandle> {
    let handle = cx.try_global::<MainWindow>()?.0;
    cx.windows().contains(&handle).then_some(handle)
}

/// Brings the app forward, opening its window again if it was closed.
pub fn show_window(cx: &mut App) {
    let Some(handle) = main_window(cx) else {
        return open_window(cx);
    };
    // An error means the window closed just now.
    handle
        .update(cx, |_, window, _| window.activate_window())
        .ok();
    cx.activate(true);
}

pub fn launch(cx: &mut App) {
    // Without an identity the system drops notifications; only `cargo parallax` builds are given one by themselves.
    cx.set_app_identity(APP_ID, NAME);
    parallax::widgets::init(cx);
    parallax_command_palette::init(cx);
    theme::install(cx);
    shell::init(cx);
    conversation::init(cx);
    cx.set_global(Boot::Waiting);
    if shell::plugin_reachable()
        && let Err(error) = parallax_notifications::listen(cx)
    {
        log::warn!("notifications can't be tapped: {error}");
    }
    let claim = claim_single_instance(
        APP_ID,
        |launch, cx| {
            open_links(launch.arguments, cx);
            show_window(cx);
        },
        cx,
    );
    cx.spawn(async move |cx| {
        match claim.await {
            Ok(instance) => cx.update(|cx| cx.set_global(Instance(instance))),
            Err(LifecycleError::AnotherCopyIsRunning) => return cx.update(|cx| cx.quit()),
            Err(error) => log::warn!("cannot claim to be the only copy: {error}"),
        }
        // The window comes first: the system may take as long as the person does to hand out the key.
        cx.update(open_window);
        let started = start(cx).await;
        cx.update(|cx| {
            let boot = match started {
                Ok(client) => {
                    store::init(client, cx);
                    call::init(cx);
                    background::init(cx);
                    // With no window open, nobody else tells of what arrives.
                    store::observe_app(cx, |cx| {
                        if main_window(cx).is_none() {
                            announce(None, cx);
                        }
                    });
                    cx.on_app_quit(|cx| {
                        store::stop(cx);
                        async {}
                    })
                    .detach();
                    parallax::on_app_opened(cx, opened);
                    // On a Mac the bundle's Info.plist does it.
                    if !cfg!(target_os = "macos") {
                        register_link_scheme(APP_ID, NAME, SCHEME, cx).detach_and_log_err(cx);
                    }
                    open_links(std::env::args().collect(), cx);
                    Boot::Ready
                }
                Err(error) => Boot::Failed(error.into()),
            };
            cx.set_global(boot);
            // Closed while it waited.
            if main_window(cx).is_none() {
                open_window(cx);
            }
        });
    })
    .detach();
}

/// The data folder and the key that seals it, from the OS's secret store. A key that can't be read is never
/// replaced: that would lose everything under it.
async fn start(cx: &mut AsyncApp) -> Result<Client, String> {
    let data_dir = app_folders(APP_ID).map_err(|e| e.to_string())?.data;
    let stored = cx
        .update(|cx| get_secret(APP_ID, STORAGE_KEY, cx))
        .await
        .map_err(|e| e.to_string())?;
    let storage_key = match stored {
        Some(hex) => {
            let bytes: Option<Vec<u8>> = (0..hex.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok())
                .collect();
            bytes
                .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
                .ok_or("The storage key in the system's keychain is damaged.")?
        }
        None => {
            let mut key = [0; 32];
            getrandom::getrandom(&mut key).map_err(|e| e.to_string())?;
            let hex: String = key.iter().map(|byte| format!("{byte:02x}")).collect();
            cx.update(|cx| set_secret(APP_ID, STORAGE_KEY, &hex, cx))
                .await
                .map_err(|e| e.to_string())?;
            key
        }
    };
    Ok(Client::start(ClientConfig {
        data_dir,
        storage_key,
        device_name: "Desktop".into(),
    }))
}

/// Links among a launch's arguments go the same way as links the OS delivers.
fn open_links(arguments: Vec<String>, cx: &mut App) {
    for link in arguments
        .into_iter()
        .filter(|a| a.starts_with(SCHEME) && a.contains(':'))
    {
        parallax::deliver_app_opened(cx, AppOpened::new(OpenedBy::Link).page(link));
    }
}

fn opened(opened: AppOpened, cx: &mut App) {
    let Some(page) = opened.page else { return };
    match opened.by {
        OpenedBy::Link => {
            store::send(Action::Go(Route::Welcome), cx);
            store::send(Action::OpenInvite { link: page }, cx);
        }
        OpenedBy::Notification => {
            if let Some((account, page)) = shell::destination(&store::state(cx), &page) {
                store::send(Action::Org(account, OrgAction::Open(page)), cx);
            }
        }
        _ => return,
    }
    show_window(cx);
}

fn open_window(cx: &mut App) {
    let bounds = restored_window_bounds(APP_ID, "main")
        .ok()
        .flatten()
        .unwrap_or_else(|| {
            WindowBounds::Windowed(Bounds::centered(None, size(px(1100.), px(720.)), cx))
        });
    let options = WindowOptions {
        window_bounds: Some(bounds),
        titlebar: Some(TitlebarOptions {
            title: Some(NAME.into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        cx.set_global(MainWindow(window.window_handle()));
        background::guard(window, cx);
        let view = cx.new(|cx| {
            let mut front = Front::new(window, cx);
            match remember_window_bounds(APP_ID, "main", window, cx) {
                Ok(subscription) => front._subscriptions.push(subscription),
                Err(error) => log::warn!("the window's place won't be remembered: {error}"),
            }
            front
        });
        cx.new(|cx| Root::new(view, window, cx))
    })
    .detach_and_log_err(cx);
}

/// How far the app has started. Waiting -> Ready, or Waiting -> Failed.
pub enum Boot {
    /// For the system's keychain, which may be asking the person.
    Waiting,
    Ready,
    Failed(SharedString),
}

impl Global for Boot {}

/// The window's content, from before the app has started.
pub struct Front {
    main: Option<Entity<Main>>,
    _subscriptions: Vec<Subscription>,
}

impl Front {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let follow = cx.observe_global_in::<Boot>(window, Self::follow);
        let mut front = Self {
            main: None,
            _subscriptions: vec![follow],
        };
        front.follow(window, cx);
        front
    }

    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(cx.global::<Boot>(), Boot::Ready) && self.main.is_none() {
            self.main = Some(cx.new(|cx| Main::new(window, cx)));
        }
        cx.notify();
    }
}

impl Render for Front {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(main) = &self.main {
            return main.clone().into_any_element();
        }
        let (title, detail) = match cx.global::<Boot>() {
            Boot::Failed(message) => ("Oniontato can't start", message.clone()),
            Boot::Waiting | Boot::Ready => ("Waiting for the system's keychain", "".into()),
        };
        empty_state(title, detail, window, cx).into_any_element()
    }
}

pub struct Main {
    focus: FocusHandle,
    announcer: Announcer,
    welcome: Entity<Welcome>,
    /// Covers the app while a recovery kit is being made or used.
    kit: Entity<KitPanel>,
    list: Entity<ListPane>,
    settings: Entity<AppSettingsPage>,
    pin: Entity<PinForm>,
    locked: bool,
    /// The open page's view, kept while it stays open.
    page: Option<((AccountId, OrgPage), AnyView)>,
    _subscriptions: Vec<Subscription>,
}

impl Main {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = vec![store::observe(window, cx, |this: &mut Self, window, cx| {
            let locked = store::state(cx).lock == Lock::Locked;
            if locked && !this.locked {
                this.forget(window, cx);
            }
            this.locked = locked;
            this.announcer.on_change(window, cx);
            announce(Some(window), cx);
            cx.notify();
        })];
        subscriptions.extend(theme::follow(window, cx));
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        // What was already there when the window opened is said too, once the window has its `Root` for toasts.
        cx.defer_in(window, |this, window, cx| {
            this.announcer.on_change(window, cx);
            announce(Some(window), cx);
        });
        Self {
            focus,
            announcer: Announcer::default(),
            welcome: cx.new(|_| Welcome::default()),
            list: cx.new(|_| ListPane::new(AccountId::default())),
            settings: cx.new(|cx| AppSettingsPage::new(window, cx)),
            kit: cx.new(|cx| KitPanel::new(window, cx)),
            pin: cx.new(|cx| PinForm::new(window, cx)),
            locked: false,
            page: None,
            _subscriptions: subscriptions,
        }
    }

    /// On locking: no view keeps what it read or what was typed, and nothing stays open over the lock.
    fn forget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.welcome = cx.new(|_| Welcome::default());
        self.list = cx.new(|_| ListPane::new(AccountId::default()));
        self.settings = cx.new(|cx| AppSettingsPage::new(window, cx));
        self.page = None;
        if let Err(error) = Modals::close_all(window, cx) {
            log::warn!("cannot close what was open: {error}");
        }
    }

    /// All there is of a locked app.
    fn locked(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let form = self.pin.clone().into_any_element();
        shell::centred("Oniontato is locked", vec![form], window, cx)
    }

    fn page(
        &mut self,
        account: AccountId,
        page: &OrgPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = (account, page.clone());
        if self.page.as_ref().is_none_or(|(shown, _)| *shown != key) {
            let view: AnyView = match *page {
                OrgPage::Home => {
                    self.page = None;
                    return empty_state(
                        "Choose a conversation",
                        "Or press Cmd/Ctrl+K.",
                        window,
                        cx,
                    )
                    .into_any_element();
                }
                OrgPage::Conversation(id) => cx
                    .new(|cx| ConversationPane::new(account, id, window, cx))
                    .into(),
                OrgPage::Profile(member) => cx
                    .new(|cx| ProfilePage::new(account, member, window, cx))
                    .into(),
                OrgPage::People => cx.new(|cx| PeoplePage::new(account, window, cx)).into(),
                OrgPage::Reports => cx.new(|cx| ReportsPage::new(account, window, cx)).into(),
                OrgPage::Devices => cx.new(|cx| DevicesPage::new(account, window, cx)).into(),
                OrgPage::Invites => cx.new(|cx| InvitesPage::new(account, window, cx)).into(),
                OrgPage::OrgSettings => cx
                    .new(|cx| OrgSettingsPage::new(account, window, cx))
                    .into(),
            };
            self.page = Some((key, view));
        }
        div()
            .size_full()
            .children(self.page.as_ref().map(|(_, view)| view.clone()))
            .into_any_element()
    }
}

impl Render for Main {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = store::state(cx);
        if state.lock == Lock::Locked {
            return self
                .locked(window, cx)
                .size_full()
                .bg(cx.theme().colors.background)
                .text_color(cx.theme().colors.foreground)
                .into_any_element();
        }
        if state.kit_step != KitStep::Idle {
            self.page = None;
            let panel = vec![self.kit.clone().into_any_element()];
            // A call still rings over the panel, which stays with what it shows while the call is answered.
            let panel = shell::centred("Recovery kit", panel, window, cx);
            return div()
                .size_full()
                .flex()
                .flex_col()
                .child(CallBanner)
                .child(div().flex_1().min_h_0().child(panel))
                .bg(cx.theme().colors.background)
                .text_color(cx.theme().colors.foreground)
                .into_any_element();
        }
        let narrow = window.viewport_size().width < px(ONE_PANE);
        let org = match &state.route {
            Route::Org { account, page } => Some((*account, page)),
            _ => None,
        };
        let gated = org.and_then(|(id, _)| {
            let account = state.accounts.iter().find(|a| a.id == id)?;
            state.needs_pin(account).then_some(account)
        });
        let (list, content) = match org {
            // The org asks for a PIN before anything of it is shown.
            Some(_) if let Some(account) = gated => {
                self.page = None;
                let id = account.id;
                let mut body = vec![
                    note(format!(
                        "{} asks for a PIN on this app. Set one to see it.",
                        account.org_name
                    ))
                    .into_any_element(),
                    self.pin.clone().into_any_element(),
                    confirmed_button(
                        "leave-gated",
                        "Sign out",
                        format!("Sign out of {} and delete its data here?", account.org_name),
                        id,
                        OrgAction::SignOut,
                    )
                    .into_any_element(),
                ];
                if account.connection == Connection::Waiting {
                    body.push(withdraw_button(id).into_any_element());
                }
                let gate = shell::centred("Set a PIN", body, window, cx);
                (None, Some(div().flex_1().min_w_0().h_full().child(gate)))
            }
            Some((account, page)) => {
                self.list.update(cx, |list, cx| list.show(account, cx));
                let home = *page == OrgPage::Home;
                let list = (!narrow || home).then(|| {
                    div()
                        .flex_none()
                        .h_full()
                        .when(narrow, |d| d.flex_1())
                        .when(!narrow, |d| {
                            d.w(px(LIST_WIDTH))
                                .border_r_1()
                                .border_color(cx.theme().colors.border)
                        })
                        .child(self.list.clone())
                });
                let back = (narrow && !home).then(|| {
                    Button::new("back", "Back")
                        .variant(Variant::Ghost)
                        .on_click(move |_, window, cx| {
                            Run::open(account, OrgPage::Home).invoke(window, cx)
                        })
                });
                let content = (!narrow || !home).then(|| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .children(back)
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .child(self.page(account, page, window, cx)),
                        )
                });
                (list, content)
            }
            None => {
                let shown = match state.route {
                    Route::AppSettings => self.settings.clone().into_any_element(),
                    _ => self.welcome.clone().into_any_element(),
                };
                (None, Some(div().flex_1().min_w_0().h_full().child(shown)))
            }
        };
        // In one pane the band goes with the list. It is there before any org too: it is the way to the settings
        // and back.
        let band = (!narrow || content.is_none() || org.is_none())
            .then(|| shell::band(&state, window, cx));
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().colors.background)
            .text_color(cx.theme().colors.foreground)
            .track_focus(&self.focus)
            .on_action(|_: &OpenPalette, window, cx| shell::open_palette(window, cx))
            .child(CallBanner)
            .children(shell::kit_bar(&state, window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .children(band)
                    .children(list)
                    .children(content),
            )
            .into_any_element()
    }
}
