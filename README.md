<p align="center"><img src="assets/brand/oniontato-mark.svg" alt="Oniontato: a smiling potato in an onion hood shaped like a chat bubble" width="180"></p>

# Oniontato

End-to-end encrypted chat and calls for macOS, Windows, Linux and the web.
Personal/family project, open source under the [AGPL-3.0](LICENSE).

The server is a relay, a mailbox and a directory. In end-to-end encrypted conversations it can't read messages, files
or calls: clients encrypt with **MLS** (RFC 9420, via OpenMLS, with a hybrid post-quantum X-Wing ciphersuite).
[What Oniontato answers for, and what it doesn't](docs/architecture-v2.md) is a hard line: server-readable channels, and
what a server must know to work, are the org's.

| Part | Stack |
| --- | --- |
| `app/` | Flutter (strict Redux: `redux` + `redux_epics` + `freezed`), SQLite3MultipleCiphers via drift |
| `app/rust/` | Rust crypto core (`oniontato_core`: OpenMLS, Ed25519, HPKE), bound with flutter_rust_bridge, native and WASM |
| `server/` | Zig 0.17 on [Anole](https://github.com/xuckless/anole), SQLite |
| `protocol/` | Protobuf wire protocol shared by app and server |

## Status

What works today is accounts and devices: invite-only sign-up, sign-in by device-key challenge, linking more devices
(desktop or web) by QR or paste code, profiles, exact username search, invites, and an MLS KeyPackage pool. There is no
messaging yet.

**The project is changing direction** to self-hosted orgs: anyone can run a server from their own computer, create an org
and invite people. The app and the server are being rewritten in Rust. See the [roadmap](docs/roadmap.md), the
[design](docs/architecture-v2.md) and the [org settings](docs/org-settings.md). The rest of this page describes the
current code.

## Requirements

- Zig 0.17.0, Flutter 3.47 (stable), Rust stable + `wasm32-unknown-unknown`
- Nightly Rust with `rust-src` (web build only): `rustup component add rust-src --toolchain nightly`
- `protoc` + `dart pub global activate protoc_plugin` (only to regenerate protos)
- `cargo install flutter_rust_bridge_codegen --version 2.13.0`
- Linux (Fedora): `sudo dnf install clang cmake ninja-build gtk3-devel libsecret-devel pkg-config`
  (Ubuntu: `clang cmake ninja-build libgtk-3-dev libsecret-1-dev pkg-config`)
- Windows: Visual Studio 2022 with "Desktop development with C++"

## Run it locally

```sh
cp server/.env.example server/.env
make run-server            # http://localhost:3000; first start logs a one-time admin invite
make run-desktop           # in another terminal; server address: http://localhost:3000
make run-desktop PROFILE=second   # a second, separate device on the same machine
make run-web               # builds the web app; the server serves it at http://localhost:3000
```

Tests: `make test` (server, Rust, Flutter) and `make test-rust-wasm`.

## Security notes

- Private keys stay inside the Rust core. At rest they are encrypted with a key
  held by the OS keychain (desktop) or a non-extractable WebCrypto key (web).
- Web clients trust the server that serves their code; the server sends a strict
  CSP and serves the app from its own origin only.
- Profiles (display name, avatar) are visible to the server by design.
