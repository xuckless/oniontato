<p align="center"><img src="assets/brand/oniontato-mark.svg" alt="Oniontato: a smiling potato in an onion hood shaped like a chat bubble" width="180"></p>

# Oniontato

Chat, files and calls, hosted by you. Run the server on your own computer, create an org, invite people. Messages, files
and calls are end-to-end encrypted, so not even the server can read them.

**Not ready for everyday use.** There are no installers yet, and it has only been tested automatically, on Linux. macOS
and Windows are planned from the start but untested. No outside security review has been done.

## What it does

- **Chat:** direct messages, groups and channels, with replies, reactions, edits, deletion and disappearing messages.
- **Files:** encrypted before they leave your device, with size and storage limits set by the org.
- **Calls:** voice, video and screen sharing, for 8 people unless the org changes it. Not yet tried with real cameras and microphones.
- **Several orgs at once**, each on its own server with its own keys. Link more devices by QR or paste code.
- **For orgs:** roles, invites, join approval, rules, how long things are kept, moderation and an audit log.
- **For hosts:** a dashboard for everything, automatic certificates, encrypted backups, and hosting behind your own
  Cloudflare Tunnel, Tailscale, ngrok or reverse proxy ([what works through each](docs/architecture-v2.md#behind-your-own-tunnel-or-proxy)).

Threads, pins, reports and forwarding work underneath; their screens are being built.
What comes after is in the [roadmap](docs/roadmap.md).

## What the encryption covers

Conversations use **MLS** (RFC 9420, through OpenMLS) with a hybrid post-quantum key exchange. The server can't read them.
It does know who is in which conversation, when they write, and how much.

An org can also allow **server-readable channels**, which are always labelled. The org can read everything in those.

[What Oniontato answers for, and what it doesn't](docs/architecture-v2.md#what-oniontato-answers-for-and-what-it-doesnt)
is the exact line.

## Try it from source

You need [Rust](https://rustup.rs) (the right version installs itself) and a C and C++ compiler with CMake. So far it
has only been built on Fedora Linux; other systems may need more packages.

```sh
git clone https://github.com/xuckless/oniontato && cd oniontato
cargo build -p oniontato-server -p oniontato-dashboard -p oniontato

cargo run -p oniontato-dashboard    # start a server, create an org, copy the invite link
cargo run -p oniontato              # paste the link to join
```

Without a domain, enter the address of your tunnel, proxy or tailnet in the dashboard's server settings, and invites work
from other computers. With none of these, they work only on the server's own computer for now.

To run the server without the dashboard: `cargo run -p oniontato-server -- --help`.

## Where things are

| Folder | What |
| --- | --- |
| `apps/client`, `apps/dashboard` | The two apps, made with [Parallax](https://github.com/xuckless/parallax) |
| `crates/server`, `crates/relay` | The server, and the relay for servers without a domain |
| `crates/client-core`, `crates/crypto`, `crates/media` | The client without its interface, encryption, call media |
| `crates/protocol`, `crates/admin-api` | What goes over the network (Protobuf) |
| `crates/policy` | [Org settings](docs/org-settings.md) |
| `tests/e2e` | Tests with real servers and clients |

The first version, in Flutter and Zig, is kept in the branch `archive/flutter`.

The [design](docs/architecture-v2.md) explains why it is built this way. To help, read [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

The server and relay are AGPL-3.0, the apps MPL-2.0 and the libraries Apache-2.0: see [LICENSES.md](LICENSES.md). The name
"Oniontato" and the logo are not licensed.
