# Build brief

How the Rust rewrite is divided. Design: [architecture-v2.md](architecture-v2.md) · order: [roadmap.md](roadmap.md) ·
settings: [org-settings.md](org-settings.md).

## Rules

1. **Parallax first.** Before writing anything an app framework might have (widget, layout, dialog, file picker, tray, sound, notification,
   secret storage, Markdown, table, palette, single instance, link scheme), look in Parallax and its plugins. Build only
   what is missing, and say what in your report. Never guess its API: read the docs or the source.
2. **Edit only the folders you own.** An interface file that another crate depends on may gain things; don't rename or remove any. If a
   contract is wrong, make the smallest change, fix every crate that uses it, and report it.
3. Real code only: no stubs that pretend, no `todo!()`, no fake data outside `fixtures`. What isn't done returns a typed
   error and is in your report.
4. No `unwrap` or `panic!` outside tests. No `unsafe` (media may allow it per block, with a SAFETY comment).
5. Never log keys, tokens, invite codes, message text or file names.
6. Tests that wait on conditions, not sleeps. Each stays under a few seconds.
7. Don't open a window or start the apps: the owner drives them. Test interfaces with Parallax's headless test kit.
8. New dependencies: MIT, Apache-2.0, BSD, ISC, Zlib, MPL-2.0, Unicode or CC0 only. Versions go in the root `Cargo.toml`.
9. No crate but `server` and `relay` may depend on `oniontato-server` or `oniontato-relay` (AGPL), except
   `apps/dashboard`, which starts the server as a child process instead of linking it, and tests.
10. Don't commit or push.

Build with your group's folder so that nobody waits: `CARGO_TARGET_DIR=target/<group> cargo … -j 4`.
Done means: `cargo test -p <crate>` passes and `cargo clippy -p <crate> --all-targets -- -D warnings` is clean.

## Who owns what

| Group | Owns |
|---|---|
| core | `crates/crypto`, `crates/client-core` |
| server | `crates/policy`, `crates/server` |
| relay | `crates/tunnel`, `crates/relay` |
| ui | `crates/ui-kit` (not `policy_form.rs`), `apps/client` |
| dash | `apps/dashboard`, `crates/ui-kit/src/policy_form.rs` |
| media | `crates/media` |
| docs | `spec/`, `licenses/`, `.github/`, `deny.toml`, `Makefile`, `CONTRIBUTING.md` |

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
`client.media(...)` hooks a `CallMedia` factory in. Reducer in `reducer.rs`, pure, unit tested; effects by feature.
Storage: one SQLite file for each account, every value sealed with the storage key. Reconnect with backoff and jitter. The server
key is pinned from the invite; on `wss` the served certificate must match `tls_cert_sha256` when it is given. Feature `fixtures`:
`fixtures::demo()` gives a rich `AppState` for interface tests.

## server

Library plus the binary `oniontato-server` (`serve`, `admin-token`, `backup`). Axum, one SQLite file (WAL) and a blob folder.
Modules by feature; each request handler checks role and policy in one place. Admin API as in `oniontato-admin-api`;
the token is made on first start, in a file only the owner may read. Built-in certificate (Let's Encrypt), STUN and TURN on
the call port, and the tunnel to a relay. Everything is rate limited and size limited. Events live in a per-device mailbox.
TURN credentials last as long as the call and carry the org's bandwidth cap.

## relay and tunnel

The home server dials out over TLS and authenticates with its server key. Streams are multiplexed; for each public TCP
connection the relay reads the SNI only and passes the bytes on. Names `<slug>.<relay domain>` are first come, bound to the server key,
stored in SQLite, revocable by the operator, limited in rate, traffic and connections. The home server gets its own
certificate through the relay (TLS-ALPN-01 passes through).

## Interfaces

Parallax neutral theme with our colours in one file of `ui-kit` (seed `#7A4E9C`, potato `#E3B26C`), light and dark. Org band 64 px, list 260 px, conversation
fills the rest; one pane under 700 px. Keyboard first: Cmd/Ctrl+K palette, Up edits the last message, Escape closes.
Every state is drawn: empty, loading, offline, failed. Encrypted or server-readable is always in the header, in words.
