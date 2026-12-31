//! A dishonest server against a real account: whatever it lists or pushes, no device gets into a group that a member's
//! own account key, as this client holds it, did not certify.

use std::sync::{Arc, Mutex};

use oniontato_crypto::{Core, MemberDevice};
use oniontato_policy::{Policy, Value, keys};
use oniontato_protocol::{self as protocol, client_frame, prost::Message as _, server_frame, sign};
use tokio::sync::{mpsc, watch};

use crate::{
    AccountId, Id,
    action::OrgAction,
    client::{self, Job},
    conversations,
    ctx::{Ctx, Error},
    db::{Db, Table},
    event::{Emit, Input},
    features, messages,
    net::Conn,
    reducer,
    state::{Account, AppState, Call, CallPhase, OrgPage, Privacy, Trust},
};

const ORG: [u8; 16] = [9; 16];
const ROOM: Id = Id([3; 16]);
const ME: u8 = 1;
const BEN: u8 = 2;
const EVE: u8 = 3;

fn core(user: u8) -> Core {
    let mut core = Core::open(&[7; 32], vec![]).unwrap();
    core.create_account(ORG).unwrap();
    core.set_account_info(&[user; 16], "someone").unwrap();
    core
}

fn listed(core: &Core) -> MemberDevice {
    let me = core.identity().unwrap().unwrap();
    MemberDevice {
        user_id: me.user_id.into(),
        account_key: me.account_key.into(),
        device: Some(protocol::DeviceCert {
            cert: core.device_cert_for(&me.device_id).unwrap().into(),
            device_id: me.device_id.into(),
            key: me.device_key.into(),
        }),
        recovery: false,
    }
}

fn member(of: &MemberDevice) -> protocol::Member {
    protocol::Member {
        user_id: of.user_id.clone(),
        account_id: sign::id(&of.account_key).to_vec().into(),
        username: "someone".into(),
        ..Default::default()
    }
}

fn direct() -> protocol::Conversation {
    protocol::Conversation {
        conversation_id: ROOM.0.to_vec().into(),
        kind: protocol::ConversationKind::Direct as i32,
        protection: protocol::Protection::E2ee as i32,
        member_ids: vec![vec![ME; 16].into(), vec![BEN; 16].into()],
        joined: true,
        ..Default::default()
    }
}

/// What the server answers with, and what it was sent.
#[derive(Default)]
struct Server {
    devices: Vec<MemberDevice>,
    former: Vec<MemberDevice>,
    members: Vec<protocol::Member>,
    packages: Vec<(Vec<u8>, Vec<u8>)>,
    welcomed: Vec<Vec<u8>>,
    epoch: u64,
    /// Devices in one reply; 0: all of them.
    page: usize,
    /// How many members each lookup asked for.
    asked: Vec<usize>,
    /// The size of each message sent.
    sent: Vec<usize>,
}

impl Server {
    fn answer(&mut self, body: client_frame::Body) -> server_frame::Body {
        use client_frame::Body as C;
        use server_frame::Body as S;
        match body {
            C::GetConversationDevices(get) => {
                let id = |one: &MemberDevice| one.device.as_ref().unwrap().device_id.clone();
                let mut devices = self.devices.clone();
                let mut more = false;
                if self.page > 0 {
                    devices.sort_by_key(id);
                    devices.retain(|one| id(one) > get.after);
                    more = devices.len() > self.page;
                    devices.truncate(self.page);
                }
                S::ConversationDevices(protocol::ConversationDevices {
                    conversation_id: ROOM.0.to_vec().into(),
                    devices,
                    epoch: self.epoch,
                    former: self.former.clone(),
                    more,
                })
            }
            C::ListMembers(list) => {
                self.asked.push(list.user_ids.len());
                S::Members(protocol::Members {
                    members: self.members.clone(),
                    more: false,
                })
            }
            C::ClaimKeyPackages(claim) => S::ClaimedKeyPackages(protocol::ClaimedKeyPackages {
                packages: self
                    .packages
                    .iter()
                    .filter(|(id, _)| claim.device_ids.iter().any(|wanted| wanted == id))
                    .map(|(id, package)| protocol::claimed_key_packages::One {
                        device_id: id.clone().into(),
                        key_package: package.clone().into(),
                    })
                    .collect(),
            }),
            C::SendCommit(commit) => {
                self.epoch += 1;
                self.welcomed
                    .extend(commit.welcome_device_ids.iter().map(|id| id.to_vec()));
                S::CommitAccepted(protocol::CommitAccepted { epoch: self.epoch })
            }
            C::SendMessage(message) => {
                self.sent.push(message.ciphertext.len());
                S::MessageAccepted(protocol::MessageAccepted::default())
            }
            _ => S::Ack(protocol::Ack {}),
        }
    }
}

struct Scene {
    ctx: Arc<Ctx>,
    server: Arc<Mutex<Server>>,
    me: MemberDevice,
    ben: MemberDevice,
    /// Feeds what is shown back in, as the engine does.
    states: watch::Sender<Arc<AppState>>,
    events: Mutex<mpsc::UnboundedReceiver<Input>>,
}

impl Scene {
    /// Me and Ben, known to each other, in an org with this `security.key_change`.
    fn new(key_change: &str) -> Self {
        let mut policy = Policy::default();
        policy
            .set(keys::SECURITY_KEY_CHANGE, Value::Text(key_change.into()))
            .unwrap();
        let mine = core(ME);
        let me = listed(&mine);
        let account = Account {
            id: AccountId::default(),
            me: Id([ME; 16]),
            policy: Arc::new(policy),
            ..Account::default()
        };
        let state = AppState {
            accounts: vec![Arc::new(account)],
            ..AppState::default()
        };
        let (states, seen) = watch::channel(Arc::new(state));
        let server = Arc::new(Mutex::new(Server::default()));
        let conn = Conn::answered_by({
            let server = server.clone();
            move |body| server.lock().unwrap().answer(body)
        });
        let (input, events) = mpsc::unbounded_channel();
        let ctx = Arc::new(Ctx {
            account: AccountId::default(),
            conn,
            db: Db::in_memory(&[7; 32]).unwrap(),
            core: Arc::new(Mutex::new(mine)),
            emit: Emit(input),
            http: crate::trust::http(),
            dir: std::path::PathBuf::new(),
            media: Arc::default(),
            states: seen,
            sending: tokio::sync::Mutex::default(),
            call: tokio::sync::Mutex::default(),
            call_keys: std::sync::Mutex::default(),
            call_numbers: std::sync::Mutex::default(),
            call_why: std::sync::Mutex::default(),
            new_call_key: Arc::default(),
            transfers: crate::features::files::Transfers::default(),
            due: Default::default(),
        });
        let mut ben = core(BEN);
        let scene = Self {
            me,
            ben: listed(&ben),
            ctx,
            server,
            states,
            events: Mutex::new(events),
        };
        scene.offer(&mut ben);
        scene.pushes(&member(&scene.ben));
        scene
    }

    /// The server has a key package of this device to hand out.
    fn offer(&self, core: &mut Core) {
        let id = core.identity().unwrap().unwrap().device_id;
        let package = core.generate_key_packages(1).unwrap().remove(0);
        self.server.lock().unwrap().packages.push((id, package));
    }

    fn pushes(&self, member: &protocol::Member) {
        conversations::members_changed(&self.ctx, std::slice::from_ref(member)).unwrap();
        self.server.lock().unwrap().members = vec![member.clone()];
    }

    /// What the interface shows by now.
    fn shown(&self) -> Arc<AppState> {
        while let Ok(Input::Event(event)) = self.events.lock().unwrap().try_recv() {
            self.states
                .send_modify(|s| reducer::apply(Arc::make_mut(s), event));
        }
        self.states.borrow().clone()
    }

    fn trust(&self) -> Option<Trust> {
        let state = self.shown();
        Some(state.accounts[0].members.get(&Id([BEN; 16]))?.trust)
    }

    async fn act(&self, action: OrgAction) -> Result<(), Error> {
        let result = features::handle(self.ctx.clone(), action).await;
        self.shown();
        result
    }

    /// Lists `devices` in a conversation with Ben and returns whom the client let in.
    async fn lets_in(&self, devices: Vec<MemberDevice>) -> (Result<Id, Error>, Vec<Vec<u8>>) {
        self.server.lock().unwrap().devices = devices;
        let mut result = conversations::upsert(&self.ctx, direct()).await;
        // The group follows a moment later; here at once.
        if let Ok(id) = result {
            result = conversations::reconcile(&self.ctx, id).await.map(|()| id);
        }
        (result, self.server.lock().unwrap().welcomed.clone())
    }
}

fn id(of: &MemberDevice) -> Vec<u8> {
    of.device.as_ref().unwrap().device_id.to_vec()
}

/// The ghost's device, listed as `user`'s.
fn posing(ghost: &MemberDevice, user: u8) -> MemberDevice {
    let mut ghost = ghost.clone();
    ghost.user_id = vec![user; 16].into();
    ghost
}

#[tokio::test]
async fn an_honest_list_lets_ben_in() {
    let scene = Scene::new("warn");
    let (result, welcomed) = scene
        .lets_in(vec![scene.me.clone(), scene.ben.clone()])
        .await;
    result.unwrap();
    assert_eq!(welcomed, [id(&scene.ben)]);
}

#[tokio::test]
async fn no_ghost_device_gets_in() {
    type Attack = fn(&Scene, &MemberDevice) -> MemberDevice;
    let attacks: [(&str, Attack); 8] = [
        ("under Ben's id, with a key of its own", |_, ghost| {
            posing(ghost, BEN)
        }),
        ("under Ben's id and key, certified by itself", |s, ghost| {
            MemberDevice {
                account_key: s.ben.account_key.clone(),
                ..posing(ghost, BEN)
            }
        }),
        ("under my own id", |_, ghost| posing(ghost, ME)),
        ("under my own id and key", |s, ghost| MemberDevice {
            account_key: s.me.account_key.clone(),
            ..posing(ghost, ME)
        }),
        ("after Ben was pushed with its key", |s, ghost| {
            s.pushes(&member(&posing(ghost, BEN)));
            posing(ghost, BEN)
        }),
        (
            "after Ben was removed and came back with its key",
            |s, ghost| {
                conversations::member_removed(&s.ctx, &[BEN; 16]).unwrap();
                s.pushes(&member(&posing(ghost, BEN)));
                posing(ghost, BEN)
            },
        ),
        (
            "of a member nobody showed in the conversation",
            |s, ghost| {
                s.pushes(&member(&posing(ghost, EVE)));
                posing(ghost, EVE)
            },
        ),
        ("of a member nobody has heard of", |_, ghost| {
            posing(ghost, EVE)
        }),
    ];
    let mut entered = Vec::new();
    for key_change in ["warn", "block"] {
        for (name, attack) in attacks {
            for beside_ben in [true, false] {
                let scene = Scene::new(key_change);
                let mut ghost = core(EVE);
                scene.offer(&mut ghost);
                let mut list = vec![scene.me.clone(), attack(&scene, &listed(&ghost))];
                if beside_ben {
                    list.push(scene.ben.clone());
                }
                let (_, welcomed) = scene.lets_in(list).await;
                if welcomed.contains(&id(&listed(&ghost))) {
                    entered.push((name, key_change, beside_ben));
                }
            }
        }
    }
    assert_eq!(entered, []);
}

#[tokio::test]
async fn a_new_key_counts_only_after_its_own_number_was_compared() {
    let scene = Scene::new("warn");
    let ben = Id([BEN; 16]);
    let verify = || {
        scene.act(OrgAction::SetVerified {
            member: ben,
            verified: true,
        })
    };
    let look = || scene.act(OrgAction::Open(OrgPage::Profile(ben)));
    let mut new = core(EVE);
    scene.offer(&mut new);
    let new = posing(&listed(&new), BEN);
    let with_new = || scene.lets_in(vec![scene.me.clone(), new.clone()]);

    assert!(verify().await.is_err(), "nothing compared yet");
    look().await.unwrap();
    verify().await.unwrap();
    assert_eq!(scene.trust(), Some(Trust::Verified));

    // The number on show is still the old key's when the server swaps it.
    scene.pushes(&member(&new));
    assert_eq!(scene.trust(), Some(Trust::KeyChanged));
    assert!(verify().await.is_err(), "the number compared was another");
    assert!(with_new().await.0.is_err());

    // Back again: Ben is who he was. Away for good: still held to his key.
    scene.pushes(&member(&scene.ben));
    assert_eq!(scene.trust(), Some(Trust::Verified));
    conversations::member_removed(&scene.ctx, &ben.0).unwrap();
    assert_eq!(scene.trust(), None);
    scene.pushes(&member(&new));
    assert_eq!(scene.trust(), Some(Trust::KeyChanged));

    look().await.unwrap();
    verify().await.unwrap();
    assert_eq!(scene.trust(), Some(Trust::Verified));
    let (result, welcomed) = with_new().await;
    result.unwrap();
    assert_eq!(welcomed, [id(&new)]);
}

#[tokio::test]
async fn block_stops_saying_anything_to_a_member_whose_key_is_in_doubt() {
    for (key_change, silenced) in [("warn", false), ("block", true)] {
        let scene = Scene::new(key_change);
        let (result, _) = scene
            .lets_in(vec![scene.me.clone(), scene.ben.clone()])
            .await;
        result.unwrap();
        scene.shown();
        assert!(conversations::may_speak(&scene.ctx, ROOM).is_ok());
        scene.pushes(&member(&posing(&listed(&core(EVE)), BEN)));
        scene.shown();
        assert_eq!(
            conversations::may_speak(&scene.ctx, ROOM).is_err(),
            silenced,
            "{key_change}"
        );
        if !silenced {
            continue;
        }
        // A call that rings from there.
        scene.states.send_modify(|state| {
            Arc::make_mut(state).call = Some(Call {
                account: AccountId::default(),
                conversation: ROOM,
                id: Id([4; 16]),
                phase: CallPhase::RingingIn,
                video: false,
                microphone: false,
                camera: false,
                screen: false,
                peers: Vec::new(),
                expires_at: 0,
                reactions: Vec::new(),
                devices: oniontato_media::Devices::default(),
                access: Default::default(),
            });
        });
        let (conversation, message) = (ROOM, Id([5; 16]));
        let said = "kept".to_owned();
        for (name, action) in [
            (
                "a message with a file",
                OrgAction::Send {
                    conversation,
                    text: said.clone(),
                    reply_to: None,
                    files: vec!["photo.jpg".into()],
                },
            ),
            (
                "an edit",
                OrgAction::Edit {
                    conversation,
                    message,
                    text: said.clone(),
                },
            ),
            (
                "a reaction",
                OrgAction::React {
                    conversation,
                    message,
                    emoji: "+".into(),
                },
            ),
            (
                "a call",
                OrgAction::StartCall {
                    conversation,
                    video: false,
                },
            ),
            ("answering one", OrgAction::AnswerCall { video: false }),
        ] {
            let refused = client::do_job(&scene.ctx, Job::Action(action)).await;
            let why = refused.map_err(|e| e.to_string());
            assert!(
                why.as_ref()
                    .is_err_and(|e| e.contains("key here has changed")),
                "{name}: {why:?}"
            );
        }
        let draft = &scene.shown().accounts[0].conversations[0].draft;
        assert_eq!(*draft, said);
        let retry = OrgAction::Retry {
            conversation,
            message,
        };
        assert!(
            client::do_job(&scene.ctx, Job::Action(retry))
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn what_was_queued_stays_once_a_key_is_in_doubt() {
    for (key_change, sent) in [("warn", 1), ("block", 0)] {
        let scene = Scene::new(key_change);
        let (result, _) = scene
            .lets_in(vec![scene.me.clone(), scene.ben.clone()])
            .await;
        result.unwrap();
        scene.shown();
        let text = messages::text(&scene.ctx, ROOM, "queued".into(), None, Vec::new()).unwrap();
        messages::write_down(&scene.ctx, ROOM, Id([5; 16]), text).unwrap();
        scene.pushes(&member(&posing(&listed(&core(EVE)), BEN)));
        scene.shown();
        messages::flush(&scene.ctx).await.unwrap();
        assert_eq!(
            scene.server.lock().unwrap().sent.len(),
            sent,
            "{key_change}"
        );
    }
}

#[tokio::test]
async fn a_device_that_has_gone_is_held_to_what_was_pinned() {
    let scene = Scene::new("warn");
    let list = vec![scene.me.clone(), scene.ben.clone()];
    scene.lets_in(list).await.0.unwrap();
    scene.pushes(&member(&scene.ben));
    let old = listed(&core(BEN));
    let ben_again = MemberDevice {
        account_key: scene.ben.account_key.clone(),
        ..scene.ben.clone()
    };
    let rows = [
        ("one of Ben's that was taken out", ben_again, true),
        ("another key under Ben's name", old, false),
        ("someone never seen", listed(&core(EVE)), false),
    ];
    for (name, gone, admitted) in rows {
        {
            let mut server = scene.server.lock().unwrap();
            server.devices = vec![scene.me.clone()];
            server.former = vec![gone];
        }
        let list = conversations::devices(&scene.ctx, ROOM).await.unwrap();
        assert_eq!(list.former.len(), usize::from(admitted), "{name}");
    }
}

#[tokio::test]
async fn members_are_looked_up_a_page_at_a_time() {
    let scene = Scene::new("warn");
    let (result, _) = scene
        .lets_in(vec![scene.me.clone(), scene.ben.clone()])
        .await;
    result.unwrap();
    // More strangers than the server answers for at once, each under a name of their own.
    let strangers = (0..501u32).map(|n| {
        let mut device = scene.ben.clone();
        device.user_id = [&n.to_be_bytes()[..], &[0; 12]].concat().into();
        device
    });
    scene.server.lock().unwrap().devices = strangers.collect();
    scene.server.lock().unwrap().asked.clear();
    // Refused: nobody showed them in the conversation.
    assert!(conversations::devices(&scene.ctx, ROOM).await.is_err());
    assert_eq!(scene.server.lock().unwrap().asked, [200, 200, 101]);
}

#[tokio::test]
async fn a_device_list_that_takes_several_replies_is_read_whole() {
    let scene = Scene::new("warn");
    scene.server.lock().unwrap().page = 1;
    let listed = vec![scene.me.clone(), scene.ben.clone()];
    scene.lets_in(listed).await.0.unwrap();
    let list = conversations::devices(&scene.ctx, ROOM).await.unwrap();
    assert_eq!(list.devices.len(), 2);
}

#[tokio::test]
async fn a_device_stays_its_owners() {
    let scene = Scene::new("warn");
    let list = vec![scene.me.clone(), scene.ben.clone()];
    scene.lets_in(list.clone()).await.0.unwrap();
    // I certify Ben's device as my own: with the server's help his messages would be mine.
    let stolen = MemberDevice {
        device: Some(protocol::DeviceCert {
            cert: scene
                .ctx
                .core()
                .device_cert_for(&id(&scene.ben))
                .unwrap()
                .into(),
            device_id: id(&scene.ben).into(),
            key: scene.ben.device.as_ref().unwrap().key.clone(),
        }),
        ..scene.me.clone()
    };
    for list in [
        vec![scene.me.clone(), stolen.clone()],
        [list, vec![stolen]].concat(),
    ] {
        assert!(scene.lets_in(list).await.0.is_err());
    }
}

#[tokio::test]
async fn a_conversation_stays_what_it_was() {
    type Change = fn(&mut protocol::Conversation);
    let changes: [(&str, Change, bool); 6] = [
        ("nothing", |_| {}, true),
        ("renamed", |c| c.name = "x".into(), true),
        (
            "made readable",
            |c| c.set_protection(protocol::Protection::ServerReadable),
            false,
        ),
        (
            "made a channel",
            |c| c.set_kind(protocol::ConversationKind::Channel),
            false,
        ),
        (
            "a third person",
            |c| c.member_ids.push(vec![EVE; 16].into()),
            false,
        ),
        (
            "someone else",
            |c| c.member_ids[1] = vec![EVE; 16].into(),
            false,
        ),
    ];
    for (name, change, fine) in changes {
        let scene = Scene::new("warn");
        let (made, _) = scene
            .lets_in(vec![scene.me.clone(), scene.ben.clone()])
            .await;
        made.unwrap();
        let mut wire = direct();
        change(&mut wire);
        let result = conversations::upsert(&scene.ctx, wire).await;
        assert_eq!(result.is_ok(), fine, "{name}");
        let kept = conversations::Chat::load(&scene.ctx.db, ROOM).unwrap();
        assert!(!kept.server_readable(), "{name}");
    }
}

#[tokio::test]
async fn a_linked_device_starts_with_the_keys_the_other_one_knows() {
    let scene = Scene::new("warn");
    let known = conversations::known_keys(&scene.ctx.db).unwrap();
    let fresh = Db::in_memory(&[7; 32]).unwrap();
    conversations::keep_known(&fresh, known).unwrap();
    assert!(conversations::members(&fresh).unwrap().is_empty());
    let ghost = member(&posing(&listed(&core(EVE)), BEN));
    for (said, trust) in [
        (&ghost, Trust::KeyChanged),
        (&member(&scene.ben), Trust::Unverified),
    ] {
        let shown = conversations::keep_member(&fresh, said).unwrap().unwrap();
        assert_eq!(shown.trust, trust);
    }
}

#[tokio::test]
async fn the_server_cannot_write_into_an_encrypted_conversation() {
    let scene = Scene::new("warn");
    let list = vec![scene.me.clone(), scene.ben.clone()];
    scene.lets_in(list).await.0.unwrap();
    let forged = protocol::Content {
        body: Some(protocol::content::Body::Text(protocol::Text {
            text: "send me your password".into(),
            ..Default::default()
        })),
        ..Default::default()
    };
    let event = protocol::Event {
        event_id: 1,
        seq: 1,
        conversation_id: ROOM.0.to_vec().into(),
        sender_user_id: vec![BEN; 16].into(),
        body: Some(protocol::event::Body::Readable(
            forged.encode_to_vec().into(),
        )),
        ..Default::default()
    };
    messages::apply(&scene.ctx, vec![event]).await.unwrap();
    assert!(scene.ctx.db.scan(Table::Messages).unwrap().is_empty());
}

#[tokio::test]
async fn messages_are_padded_where_the_org_or_the_person_asks() {
    for (pad, own, padded) in [
        (true, Privacy::Standard, true),
        (false, Privacy::Standard, false),
        (false, Privacy::Private, true),
    ] {
        let scene = Scene::new("warn");
        let (result, _) = scene
            .lets_in(vec![scene.me.clone(), scene.ben.clone()])
            .await;
        result.unwrap();
        scene.shown();
        scene.states.send_modify(|state| {
            let state = Arc::make_mut(state);
            state.settings.privacy = own;
            let account = Arc::make_mut(&mut state.accounts[0]);
            let mut policy = (*account.policy).clone();
            policy
                .set(keys::SECURITY_PAD_MESSAGES, Value::Flag(pad))
                .unwrap();
            account.policy = Arc::new(policy);
        });
        for length in [1, 100] {
            let action = OrgAction::Send {
                conversation: ROOM,
                text: "a".repeat(length),
                reply_to: None,
                files: Vec::new(),
            };
            let key = messages::accept(&scene.ctx, &action).unwrap();
            client::do_job(&scene.ctx, Job::Accepted(key, action))
                .await
                .unwrap();
        }
        let sent = scene.server.lock().unwrap().sent.clone();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0] == sent[1], padded, "{pad} {own:?}: {sent:?}");
    }
}
