//! One WebSocket: its states, and where each `ClientFrame` goes.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::Router;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade, close_code};
use axum::extract::{ConnectInfo, Extension, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use oniontato_policy::keys;
use oniontato_protocol::prost::Message as _;
use oniontato_protocol::{self as protocol, MAX_FRAME, WS_PATH, client_frame, server_frame};
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until};

use crate::app::{App, Outbound, QUEUE, asked_to_stop};
use crate::directory::{self, Holder};
use crate::reach::Door;
use crate::session::{self, Entry, Greeting, Session, SignedIn};
use crate::tls::CertHash;
use crate::{
    Error, Reply, account, approvals, calls, conversations, delivery, devices, files, history,
    invites, keys as key_packages, linking, mailbox, members, orgs, policy, recovery, reports,
    roles,
};

pub fn routes() -> Router<Arc<App>> {
    Router::new().route(WS_PATH, get(upgrade))
}

async fn upgrade(
    State(app): State<Arc<App>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Extension(certificate): Extension<CertHash>,
    Extension(door): Extension<Door>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let text = |name| {
        headers
            .get(name)
            .and_then(|value: &axum::http::HeaderValue| value.to_str().ok())
    };
    let origin = text(header::ORIGIN);
    // A browser may only use the server that served its page.
    if origin
        .is_some_and(|origin| origin.split_once("://").map(|(_, host)| host) != text(header::HOST))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let web = origin.is_some();
    let slot = match app.limits.connect(peer.ip()) {
        Ok(slot) => slot,
        Err(_) => return StatusCode::TOO_MANY_REQUESTS.into_response(),
    };
    ws.max_message_size(MAX_FRAME)
        .max_frame_size(MAX_FRAME)
        .on_upgrade(move |socket| async move {
            serve(app, socket, peer.ip(), door, web, certificate).await;
            drop(slot);
        })
}

/// The socket's lifecycle. A state that others can push to owns the receiving end.
enum Conn {
    /// The certificate it was served, and whether it came straight here.
    New(CertHash, bool),
    Greeted(Greeting),
    Linking(Greeting, [u8; 16], mpsc::Receiver<Outbound>),
    /// For an admin to let the device in.
    Waiting(Greeting, [u8; 32], u64, mpsc::Receiver<Outbound>),
    SignedIn(Box<SignedIn>, u64, mpsc::Receiver<Outbound>),
}

impl Conn {
    /// How long the client may stay silent.
    fn patience(&self) -> Duration {
        Duration::from_secs(match self {
            Self::New(..) | Self::Greeted(_) => 30,
            Self::Linking(..) => linking::TTL_MS as u64 / 1000,
            Self::Waiting(..) | Self::SignedIn(..) => 300,
        })
    }

    async fn pushed(&mut self) -> Option<Outbound> {
        match self {
            Self::Linking(_, _, rx) | Self::SignedIn(_, _, rx) | Self::Waiting(_, _, _, rx) => {
                rx.recv().await
            }
            Self::New(..) | Self::Greeted(_) => std::future::pending().await,
        }
    }
}

async fn serve(
    app: Arc<App>,
    mut socket: WebSocket,
    address: IpAddr,
    door: Door,
    web: bool,
    certificate: CertHash,
) {
    let mut conn = Conn::New(certificate, door.straight);
    let mut deadline = Instant::now() + conn.patience();
    // Held until the socket is done with: the server waits for that before it ends.
    let mut stopping = app.stopping.subscribe();
    loop {
        let frame = tokio::select! {
            () = sleep_until(deadline) => break,
            // Between two frames, so whatever was being done is done and answered.
            () = asked_to_stop(&mut stopping) => {
                let restarting = CloseFrame {
                    code: close_code::RESTART,
                    reason: "restarting".into(),
                };
                // The socket may be gone already.
                let _ = socket.send(Message::Close(Some(restarting))).await;
                break;
            }
            pushed = conn.pushed() => match (pushed, &conn) {
                // The offer or the decision, which is all a waiting device is sent: it may sign in from here on, so
                // that its answer can't overtake the change.
                (Some(Outbound::Frame(frame)), Conn::Linking(greeting, ..) | Conn::Waiting(greeting, ..)) => {
                    conn = Conn::Greeted(greeting.clone());
                    *frame
                }
                (Some(Outbound::Frame(frame)), _) => *frame,
                // It was let go without one.
                (None, Conn::Linking(greeting, ..) | Conn::Waiting(greeting, ..)) => {
                    conn = Conn::Greeted(greeting.clone());
                    continue;
                }
                (Some(Outbound::Close) | None, _) => break,
            },
            incoming = socket.recv() => {
                let bytes = match incoming {
                    Some(Ok(Message::Binary(bytes))) => Some(bytes),
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => None,
                    _ => break,
                };
                deadline = Instant::now() + conn.patience();
                let Some(bytes) = bytes else { continue };
                let Ok(frame) = protocol::ClientFrame::decode(bytes) else { break };
                let Some(body) = frame.body else { break };
                // Typing is never answered.
                let silent = matches!(body, client_frame::Body::Typing(_));
                // Pings and typing take no time and would hide what does.
                let timed = !silent && !matches!(body, client_frame::Body::Ping(_));
                let asked = Instant::now();
                // A QUIC connection may have moved since: what the org says of addresses is asked of where it is now.
                let address = door.moving.as_ref().map_or(address, |quic| quic.remote_address().ip());
                let reply = handle(&app, &mut conn, body, address, web).await;
                if timed {
                    app.stats.answers.add(asked.elapsed());
                }
                deadline = Instant::now() + conn.patience();
                if silent {
                    continue;
                }
                let body = reply.unwrap_or_else(|error| {
                    if !matches!(error, Error::Api { .. }) {
                        log::error!("{error}");
                    }
                    server_frame::Body::Error(error.to_wire())
                });
                protocol::ServerFrame { request_id: frame.request_id, body: Some(body) }
            }
        };
        if socket
            .send(Message::Binary(frame.encode_to_vec().into()))
            .await
            .is_err()
        {
            break;
        }
    }
    close(&app, conn).await;
}

async fn close(app: &Arc<App>, conn: Conn) {
    match conn {
        Conn::New(..) | Conn::Greeted(_) => {}
        Conn::Linking(_, link, _) => app.links.close(&link),
        Conn::Waiting(_, _, id, _) => app.lobby.leave(id),
        Conn::SignedIn(signed, id, _) => {
            let session = signed.session;
            app.registry.remove(id);
            if !app.registry.online(&session.user)
                && policy::cached(app, session.org).is_none_or(|p| p.flag(keys::MESSAGES_PRESENCE))
                && let Err(error) = members::announce(app, session.org, session.user).await
            {
                log::error!("{error}");
            }
        }
    }
}

/// The session, or why it ended: then the socket goes too, so it gets no more pushes and the app signs in anew.
async fn still_valid(
    app: &App,
    signed: &SignedIn,
    id: u64,
    address: IpAddr,
    active: bool,
) -> Result<Session, Error> {
    let session = session::current(app, signed.token_hash, address, active).await;
    if matches!(session, Err(Error::Api { .. })) {
        app.registry.close(id);
    }
    session
}

/// Lets a waiting device go on if its request is no longer open, however it ended.
async fn settled(app: &App, device: [u8; 32]) -> Result<(), Error> {
    let (waits, accepted) = app
        .db
        .read(move |c| {
            Ok((
                approvals::waits(c, &device)?,
                members::by_device(c, &device)?.is_some(),
            ))
        })
        .await?;
    if !waits {
        app.lobby.decided(&device, accepted);
    }
    Ok(())
}

/// Every transition of [`Conn`] is an arm here.
async fn handle(
    app: &Arc<App>,
    conn: &mut Conn,
    body: client_frame::Body,
    address: IpAddr,
    web: bool,
) -> Reply {
    use client_frame::Body as B;
    match (&*conn, body) {
        (state, B::Ping(_)) => {
            match state {
                Conn::Waiting(_, device, ..) => settled(app, *device).await?,
                Conn::SignedIn(signed, id, _) => {
                    still_valid(app, signed, *id, address, false).await?;
                }
                _ => {}
            }
            Ok(server_frame::Body::Pong(protocol::Pong {
                server_time: app.now(),
            }))
        }
        (&Conn::New(certificate, straight), B::Hello(req)) => {
            let (greeting, challenge) =
                session::hello(app, req, address, web, certificate, straight).await?;
            *conn = Conn::Greeted(greeting);
            Ok(server_frame::Body::Challenge(challenge))
        }
        // The device key this socket proved is all that names the request, so nobody can take back another's.
        (&Conn::Waiting(ref greeting, device, id, _), B::WithdrawJoinRequest(_)) => {
            let greeting = greeting.clone();
            let reply = approvals::withdraw_own(app, greeting.org, device).await?;
            app.lobby.leave(id);
            *conn = Conn::Greeted(greeting);
            Ok(reply)
        }
        (
            Conn::Greeted(greeting),
            body @ (B::Authenticate(_) | B::Resume(_) | B::Register(_) | B::Recover(_)),
        ) => {
            let joined = matches!(body, B::Register(_));
            let entry = match body {
                B::Authenticate(req) => session::authenticate(app, greeting, req, address).await,
                B::Resume(req) => session::resume(app, greeting, req, address).await,
                B::Register(req) => session::register(app, greeting, req, address).await,
                B::Recover(req) => recovery::recover(app, greeting, req, address).await,
                _ => return Err(Error::internal("not a sign-in")),
            };
            let entry = entry.inspect_err(|_| {
                app.stats.sign_ins_refused.fetch_add(1, Ordering::Relaxed);
            })?;
            let (signed, reply) = match entry {
                Entry::SignedIn(signed, reply) => (signed, reply),
                Entry::Waits(device) => {
                    let (id, rx) = app.lobby.enter(device);
                    *conn = Conn::Waiting(greeting.clone(), device, id, rx);
                    // An admin may have been faster than this socket.
                    settled(app, device).await?;
                    let directory = directory::share(app, &Holder::Device(device));
                    let waits = protocol::JoinPending { directory };
                    return Ok(server_frame::Body::JoinPending(waits));
                }
            };
            let Session {
                org, user, device, ..
            } = signed.session;
            let was_online = app.registry.online(&user);
            let (tx, rx) = mpsc::channel(QUEUE);
            let id = mailbox::connect(app, org, user, device, tx).await;
            let session = signed.session.clone();
            *conn = Conn::SignedIn(signed, id, rx);
            // The sign-in has happened; what follows may fail without undoing it.
            if joined && let Err(error) = conversations::member_joined(app, org, user).await {
                log::error!("{error}");
            }
            let presence = policy::cached(app, org).is_none_or(|p| p.flag(keys::MESSAGES_PRESENCE));
            if (joined || (presence && !was_online))
                && let Err(error) = members::announce(app, org, user).await
            {
                log::error!("{error}");
            }
            if let Err(error) = calls::greet(app, &session).await {
                log::error!("{error}");
            }
            if let Err(error) = recovery::warn_device(app, device).await {
                log::error!("{error}");
            }
            Ok(server_frame::Body::Session(*reply))
        }
        (Conn::Greeted(greeting), B::LinkOpen(req)) => {
            let (tx, rx) = mpsc::channel(QUEUE);
            let (link, opened) = linking::link_open(app, greeting.org, req, address, tx)?;
            *conn = Conn::Linking(greeting.clone(), link, rx);
            Ok(server_frame::Body::LinkOpened(opened))
        }
        (
            Conn::SignedIn(..),
            B::Hello(_)
            | B::Authenticate(_)
            | B::Resume(_)
            | B::Register(_)
            | B::Recover(_)
            | B::LinkOpen(_),
        ) => Err(Error::bad_request("This connection is already signed in.")),
        (Conn::SignedIn(signed, id, _), body) => {
            // Sent by the app on its own: none of these keeps an idle session alive.
            let active = !matches!(
                body,
                B::AckEvents(_)
                    | B::GetConversationDevices(_)
                    | B::ClaimKeyPackages(_)
                    | B::SendCommit(_)
                    | B::RejoinGroup(_)
                    | B::UploadKeyPackages(_)
                    | B::ListMembers(_)
            );
            let s = still_valid(app, signed, *id, address, active).await?;
            app.rate("requests", &s.user, app.limits.rates.requests)?;
            match body {
                B::ListMembers(r) => members::list_members(app, &s, r).await,
                B::GetAvatar(r) => members::get_avatar(app, &s, r).await,
                B::UpdateProfile(r) => members::update_profile(app, &s, r).await,
                B::SetRole(r) => members::set_role(app, &s, r).await,
                B::Moderate(r) => members::moderate(app, &s, r).await,
                B::CreateInvite(r) => invites::create_invite(app, &s, r).await,
                B::ListInvites(r) => invites::list_invites(app, &s, r).await,
                B::RevokeInvite(r) => invites::revoke_invite(app, &s, r).await,
                B::SetPolicy(r) => policy::set_policy(app, &s, address, r).await,
                B::ListDevices(r) => devices::list_devices(app, &s, r).await,
                B::RevokeDevice(r) => devices::revoke_device(app, &s, r).await,
                B::SignOut(r) => devices::sign_out(app, &s, r).await,
                B::GetKitDirectory(_) => directory::kit(app, &s).await,
                B::LinkOffer(r) => linking::link_offer(app, &s, r).await,
                B::UploadKeyPackages(r) => key_packages::upload_key_packages(app, &s, r).await,
                B::ClaimKeyPackages(r) => key_packages::claim_key_packages(app, &s, r).await,
                B::ListConversations(r) => conversations::list_conversations(app, &s, r).await,
                B::CreateConversation(r) => conversations::create_conversation(app, &s, r).await,
                B::UpdateConversation(r) => conversations::update_conversation(app, &s, r).await,
                B::ChangeMembers(r) => conversations::change_members(app, &s, r).await,
                B::JoinChannel(r) => conversations::join_channel(app, &s, r).await,
                B::LeaveConversation(r) => conversations::leave_conversation(app, &s, r).await,
                B::DeleteConversation(r) => conversations::delete_conversation(app, &s, r).await,
                B::GetConversationDevices(r) => {
                    conversations::get_conversation_devices(app, &s, r).await
                }
                B::SendCommit(r) => delivery::send_commit(app, &s, r).await,
                B::SendMessage(r) => delivery::send_message(app, &s, r).await.inspect(|_| {
                    app.stats.messages.fetch_add(1, Ordering::Relaxed);
                }),
                B::RemoveMessage(r) => delivery::remove_message(app, &s, r).await,
                B::Typing(r) => delivery::typing(app, &s, r).await,
                B::GetHistory(r) => history::get_history(app, &s, r).await,
                B::SearchHistory(r) => history::search_history(app, &s, r).await,
                B::AckEvents(r) => mailbox::ack_events(app, &s, r).await,
                B::RejoinGroup(r) => conversations::rejoin_group(app, &s, r).await,
                B::PinMessage(r) => conversations::pin_message(app, &s, r).await,
                B::ReportMessage(r) => reports::report_message(app, &s, r).await,
                B::ListReports(r) => reports::list_reports(app, &s, r).await,
                B::CloseReport(r) => reports::close_report(app, &s, r).await,
                B::CreateFile(r) => files::create_file(app, &s, r).await,
                B::FinishFile(r) => files::finish_file(app, &s, r).await,
                B::AbandonFile(r) => files::abandon_file(app, &s, r).await,
                B::TransferTicket(r) => files::transfer_ticket(app, &s, r).await,
                B::ExportAccount(r) => account::export_account(app, &s, r).await,
                B::DeleteAccount(r) => account::delete_account(app, &s, r).await,
                B::StartCall(r) => calls::start_call(app, &s, r).await,
                B::JoinCall(r) => calls::join_call(app, &s, r).await,
                B::LeaveCall(r) => calls::leave_call(app, &s, r).await,
                B::CallSignal(r) => calls::call_signal(app, &s, r).await,
                B::ListJoinRequests(r) => approvals::list_join_requests(app, &s, r).await,
                B::AnswerJoinRequest(r) => approvals::answer_join_request(app, &s, r).await,
                B::SetOrgPicture(r) => orgs::set_org_picture(app, &s, r).await,
                B::GetOrgPicture(r) => orgs::get_org_picture(app, &s, r).await,
                B::ListCustomRoles(r) => roles::list_custom_roles(app, &s, r).await,
                B::SaveCustomRole(r) => roles::save_custom_role(app, &s, r).await,
                B::DeleteCustomRole(r) => roles::delete_custom_role(app, &s, r).await,
                B::Ping(_)
                | B::Hello(_)
                | B::Authenticate(_)
                | B::Resume(_)
                | B::Register(_)
                | B::Recover(_)
                | B::LinkOpen(_) => Err(Error::internal("handled before signing in")),
                B::WithdrawJoinRequest(_) => Err(Error::bad_request(
                    "Only a device that waits has a request to take back.",
                )),
            }
        }
        _ => Err(Error::unauthenticated("Sign in first.")),
    }
}
