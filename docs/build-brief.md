# Build brief

How the Rust rewrite is divided. Design: [architecture-v2.md](architecture-v2.md) · order: [roadmap.md](roadmap.md) ·
settings: [org-settings.md](org-settings.md).

## Rules

0. **Caveman Code, always** (the owner's rule, for people and agents): read `.claude/skills/caveman-code/SKILL.md`, its
   `examples/rust.md` and `references/{declarative,state-machines,simplicity,anti-patterns}.md` before the first line of code.
   Behaviour is data in tables. Every lifecycle (connection, join, link, transfer, call, child server, tunnel) is one enum with its
   transitions in one `match (state, event)`. Then the least code that meets the brief: no duplication, no single-use helpers,
   no layers or options nobody asked for. Go through its "Before you finish" list before reporting.
1. **Parallax first.** Before writing anything an app framework might have (widget, layout, dialog, file picker, tray, sound, notification,
   secret storage, Markdown, table, palette, single instance, link scheme), look in Parallax and its plugins. Build only
   what is missing, and say what in your report. Never guess its API: read the docs or the source.
2. **Edit only the folders you own.** An interface file that another crate depends on may gain things; don't rename or remove any. If a
   contract is wrong, make the smallest change, fix every crate that uses it, and report it.
3. Real code only: no stubs that pretend, no `todo!()`, no fake data outside `fixtures`. What isn't done returns a typed
   error and is in your report.
4. No `unwrap` or `panic!` outside tests. No `unsafe` (media may allow it per block, with a SAFETY comment).
5. Never log keys, tokens, invite codes, message text or file names.
6. (Integrators) Tests wait on conditions, not sleeps. Each stays under a few seconds.
7. Don't open a window or start the apps: the owner drives them. Test interfaces with Parallax's headless test kit.
8. New dependencies: MIT, Apache-2.0, BSD, ISC, Zlib, MPL-2.0, Unicode or CC0 only. Versions go in the root `Cargo.toml`.
9. No crate but `server` and `relay` may depend on `oniontato-server` or `oniontato-relay` (AGPL), except
   `apps/dashboard`, which starts the server as a child process instead of linking it, and tests.
10. Don't commit or push.

### Writers write, integrators do the rest

**Writers** write product code from the docs, the contracts and the seams below. They write no tests and never run Cargo. The
Skink CLI (`skink code …`) is allowed for reading, editing and checking their own files. They write against the agreed names even where another writer's file doesn't exist yet. They add nothing that this
brief, the architecture, the roadmap or the settings list doesn't ask for.

**Integrators** compile, fix, connect, test and review.

## Who owns what

| Group | Owns |
|---|---|
| core | `crates/crypto`, `crates/client-core` |
| server | `crates/policy`, `crates/server` |
| relay | `crates/tunnel`, `crates/relay` |
| ui | `crates/ui-kit` (not `policy_form.rs`), `apps/client` |
| dash | `apps/dashboard`, `crates/ui-kit/src/policy_form.rs` |
| media | `crates/media` |

## crypto

Port `app/rust/src/{crypto,state,store,proto,tests}.rs` without flutter_rust_bridge; keep the persistence contract (every
change returns encrypted record mutations) and suite 0x004D. Contexts and signature inputs come from
`oniontato_protocol::context`. One `Core` is one account. Beyond today's functions `client-core` needs:

```rust
fn verify_server_hello(challenge: &Challenge, client_nonce: &[u8; 32], pinned_server_key: &[u8]) -> Result<()>;
fn create_group(&mut self, conversation: [u8; 16]) -> Result<()>;
/// Makes the leaves equal `wanted` (certs checked against each account key). None: nothing to do.
fn reconcile(&mut self, conversation: [u8; 16], wanted: &[MemberDevice], packages: &[(Vec<u8>, Vec<u8>)]) -> Result<Option<PendingCommit>>;
fn missing_devices(&self, conversation: [u8; 16], wanted: &[MemberDevice]) -> Result<Vec<Vec<u8>>>;
fn commit_accepted(&mut self, conversation: [u8; 16]) -> Result<()>;
fn commit_refused(&mut self, conversation: [u8; 16]) -> Result<()>;
fn join(&mut self, welcome: &[u8], conversation: [u8; 16]) -> Result<()>;
fn encrypt(&mut self, conversation: [u8; 16], content: &Content) -> Result<Vec<u8>>;      // pads
fn decrypt(&mut self, conversation: [u8; 16], message: &[u8]) -> Result<Received>;         // sender device + Content, or an applied commit
fn epoch(&self, conversation: [u8; 16]) -> Option<u64>;
fn call_key(&self, conversation: [u8; 16], call_id: [u8; 16]) -> Result<CallKey>;          // seals CallSignalContent; AAD binds call, from, to
struct FileKey; // XChaCha20-Poly1305 per chunk; the chunk index, chunk count and "last" flag are authenticated
```

A commit that adds a device the server didn't list, or whose cert doesn't verify, is refused. The MLS group id is the
conversation id. Keep several past epochs so late messages still decrypt.

## client-core

`Client::start(ClientConfig { data_dir, storage_key: [u8; 32], .. }) -> Client` runs its own tokio thread.
`client.state() -> Arc<AppState>`, `client.changes() -> impl Stream` (coalesced), `client.send(Action)`,
`client.media(...)` hooks a `CallMedia` factory in.
`quic.rs` dials a server that offered QUIC; `net.rs` chooses between that and TCP. Reducer in `reducer.rs`, pure, unit tested; effects by feature.
Storage: one SQLite file for each account, every value sealed with the storage key. Reconnect with backoff and jitter. The server
key is pinned from the invite; on `wss` the served certificate must match `tls_cert_sha256` when it is given. Feature `fixtures`:
`fixtures::demo()` gives a rich `AppState` for interface tests.

## server

Library plus the binary `oniontato-server` (`serve`, `admin-token`, `backup`). Axum, one SQLite file (WAL) and a blob folder.
Modules by feature; each request handler checks role and policy in one place. Admin API as in `oniontato-admin-api`;
the token is made on first start, in a file only the owner may read. Built-in certificate (Let's Encrypt), STUN and TURN on
the call port, QUIC on the HTTPS port's number (`quic.rs`), and the tunnel to a relay. Everything is rate limited and size limited. Events live in a per-device mailbox.
TURN credentials last as long as the call and carry the org's bandwidth cap.

## relay and tunnel

The home server dials out, over QUIC or else TLS, and authenticates with its server key. Each visitor has a stream of its
own (QUIC's, or yamux's over TLS); for each public TCP
connection the relay reads the SNI only and passes the bytes on. Names `<slug>.<relay domain>` are first come, bound to the server key,
stored in SQLite, revocable by the operator, limited in rate, traffic and connections. The home server gets its own
certificate through the relay (TLS-ALPN-01 passes through).

## Interfaces

Parallax neutral theme with our colours in one file of `ui-kit` (seed `#7A4E9C`, potato `#E3B26C`), light and dark. Org band 64 px, list 260 px, conversation
fills the rest; one pane under 700 px. Keyboard first: Cmd/Ctrl+K palette, Up edits the last message, Escape closes.
Every state is drawn: empty, loading, offline, failed. Encrypted or server-readable is always in the header, in words.

## Seams inside shared crates

Create only your own files. `lib.rs` declares every module below; whoever finds one missing adds the line.

**client-core.** *Sync* owns `lib.rs, client.rs, reducer.rs, event.rs, ctx.rs, db.rs, net.rs, join.rs, messages.rs,
conversations.rs, fixtures.rs`. *Features* owns `features/{linking,files,search,calls,people,org}.rs`.

```rust
// ctx.rs: what every effect gets, one for each signed-in account
pub(crate) struct Ctx { pub account: AccountId, pub conn: Conn, pub db: Db, pub core: Arc<Mutex<Core>>, pub emit: Emit, pub http: reqwest::Client }
impl Ctx { async fn save(&self, m: Vec<RecordMutation>) -> Result<(), Error>; fn state(&self) -> Arc<AppState>; }
impl Conn { async fn request(&self, body: client_frame::Body) -> Result<server_frame::Body, Error>; fn address(&self) -> String; fn token(&self) -> String; }
impl Emit { fn send(&self, event: Event); }              // to the reducer
impl Db { async fn put(&self, table: Table, key: &[u8], value: &[u8]); async fn get(..) -> Option<Vec<u8>>; async fn all(..); async fn delete(..); } // seals values
// messages.rs
pub(crate) async fn send_content(ctx: &Ctx, conversation: Id, content: Content) -> Result<(), Error>;   // encrypts or not, stores, delivers
// event.rs
pub(crate) enum Event { /* sync's own */ Feature(AccountId, features::FeatureEvent) }
// each features module
pub(crate) async fn handle(ctx: Arc<Ctx>, action: OrgAction) -> Result<(), Error>;
pub(crate) async fn on_push(ctx: Arc<Ctx>, body: &server_frame::Body) -> Result<bool, Error>;           // true: it was mine
pub(crate) fn reduce(state: &mut AppState, account: AccountId, event: FeatureEvent);                     // pure
```

**server.** *Base* owns `lib.rs, app.rs, socket.rs, session.rs, error.rs, db.rs, schema/base.sql, orgs.rs, members.rs, invites.rs,
devices.rs, linking.rs, keys.rs, policy.rs, limits.rs, audit.rs`. *Messaging* owns `schema/messaging.sql, conversations.rs, delivery.rs,
mailbox.rs, history.rs, files.rs, jobs.rs`. *Edge* owns `main.rs, config.rs, admin.rs, tls.rs, backup.rs, reach.rs, calls.rs, turn.rs`.

```rust
pub struct App { pub cfg: Config, pub db: Db, pub key: ServerKey, pub registry: Registry, pub limits: Limits, pub blobs: PathBuf }
pub struct Session { pub org: [u8; 16], pub user: [u8; 16], pub device: [u8; 32], pub role: Role, pub username: String }
pub type Reply = Result<server_frame::Body, Error>;                         // Error converts into protocol Error
// every request: pub async fn <name>(app: &Arc<App>, s: &Session, req: <Message>) -> Reply;  socket.rs dispatches
impl Db { async fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T, Error> + Send + 'static) -> Result<T, Error>; async fn write<T>(..); }  // write: one transaction
impl Registry { fn push_device(&self, device: &[u8; 32], body: server_frame::Body); fn push_user(..); fn push_org(..); fn online(..) -> bool; }
pub async fn policy::of(app: &App, org: [u8; 16]) -> Result<Arc<Policy>, Error>;
pub async fn mailbox::deliver(app: &App, devices: &[[u8; 32]], event: Event) -> Result<(), Error>;
pub fn files::routes() -> axum::Router<Arc<App>>;  pub fn admin::routes() -> axum::Router<Arc<App>>;
```

**apps/client.** *Shell* owns `main.rs, app.rs, store.rs, shell/`, and `crates/ui-kit`. *Conversation* owns `conversation/`. *Calls* owns `call/`.

```rust
// store.rs, a GPUI global fed by Client::changes(); views observe it
pub fn state(cx: &App) -> Arc<AppState>;  pub fn send(action: Action, cx: &mut App);  pub fn observe(window, cx: &mut Context<V>, ..);
// conversation/mod.rs
pub struct ConversationPane; impl ConversationPane { pub fn new(account: AccountId, conversation: Id, window: &mut Window, cx: &mut Context<Self>) -> Self }
pub fn open_create_dialog(account: AccountId, kind: ConversationKind, window: &mut Window, cx: &mut App);
// call/mod.rs
pub fn init(cx: &mut App);                       // opens and closes the call window as AppState.call changes; owns the media engine
pub struct CallBanner;                           // incoming call, drawn by the shell
```
