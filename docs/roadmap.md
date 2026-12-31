# Roadmap

Rewritten 2026-12-30 for self-hosted orgs. It replaces the earlier order (accounts, text, files, calls, groups).
Design: [architecture-v2.md](architecture-v2.md). Settings: [org-settings.md](org-settings.md).

A phase is done when its "Done when" line is true on macOS, Windows and Linux.

## 0. Prove the risky parts
Small throwaway programs, before any porting.
- A two-person video call inside a Parallax window: camera, microphone with echo cancellation, remote video.
- The Parallax web build talking to a Rust server over a WebSocket.

**Done when** both run, or we know what to change in the plan.

## 1. Rust foundation
- Cargo workspace, pinned toolchain, `cargo-deny` for licences and advisories, CI on all three desktops.
- Port the protocol, crypto core, accounts, devices and linking, with the tests that exist today.
- Built in from the start, even though used later: org ids, a server identity key, full addresses, protocol versions.
- Licence files per part. Logo and theme.
- Remove `app/` (Flutter) and the Zig server. Done: they are in the branch `archive/flutter`.

**Done when** two desktop apps can register, sign in and link against the Rust server, and no Dart or Zig is left.

## 2. The server app and orgs
- Server as a desktop app with a tray icon, and as a headless program with the same dashboard in a browser.
- Create an org; invites by link and QR; roles; members; the policy engine; the v1 settings.
- Own domain with an automatic certificate. Backups. Audit log.

**Done when** a non-technical person can install the server, create an org and invite someone.

## 3. The client and direct messages
- Org band, people and channel list, conversation. Several orgs at once, each with separate keys.
- E2EE direct messages: replies, reactions, edit, delete, receipts, typing, disappearing messages.
- Member search, safety numbers, notifications.

**Done when** one client chats in two orgs on two servers at the same time.

## 4. Channels, groups and files
- Channels and group chats, with who may create them set by the org.
- Files with size, transfer and storage limits.
- Server-readable channels, off by default and always labelled.

**Done when** every v1 message and file setting has a test that shows it being enforced.

## 5. Reachable from anywhere → public alpha
- Privacy levels in the client.
- Full setup in one or two clicks: name the org, press one button, get a working invite. It uses a free tunnel that needs no
  account, and says first what the tunnel's provider can see. A lasting address through Tailscale is offered beside it.
- A home server without a domain, an account or a server of ours: its own certificate at an IP address, its whereabouts in
  the public BitTorrent directory, and the router's port opened by itself where the router lets it. One
  click, *People anywhere*, tries the router and falls back to the Cloudflare tunnel. Later: a new reading
  key for the directory after someone is removed.
- Live numbers in the dashboard: upload and download speed, throughput, connections, load; a health page that says what to
  do next; the server's log. Kept in memory, for the whole server and never per person.
- A server that stops and starts well:
  - Clean stop: it takes no new work, finishes what is being saved, tells the apps it is restarting, then closes.
  - After a crash the dashboard starts it again, with growing pauses. After several crashes in a row it gives up and says why.
  - Power cuts: "Sent" is only said once the message is really on disk.
  - Before a restart, the dashboard says who would be cut off, such as people in a call.
- The Oniontato relay: an HTTPS address for orgs without a domain. It passes encrypted traffic through unread.
- Server registration, limits and blocking for the relay.
- HTTP/3, for servers on home Wi-Fi, where a lost packet shouldn't hold up everyone. Built on `quinn`,
  never our own QUIC; no WebTransport while no client is a browser. TCP stays as the fallback everywhere, since some networks block UDP and most
  tunnels carry only TCP. In this order:
  1. Between the home server and the relay, before the relay is hosted. The server only calls out, so its owner opens no port.
  2. Between the app and the server, for messages and files. The owner forwards one UDP port, or it stays on TCP.

**Done when** an org on a home PC, with no domain and no router changes, works through the relay.

## 6. Calls
- One-to-one voice and video, then group calls through the server, then screen sharing with audio.
- Media encrypted end to end. In-call chat, reactions, capture.

**Done when** an 8-person call holds up on a home connection, or the limit is lowered to what does.

## Polishing round
After the core is built and solid, together with the redesign of the screens.
- GIF search (Giphy or similar), and links to pictures and GIFs shown as pictures. The sender's app fetches them and sends
  them as encrypted files, so that readers never contact the other site. Off where the org or the person says so.
- Emoji picker, `@` suggestions, pasting and dropping files, a full-size picture viewer, voice messages.
- Notification levels, do not disturb, push to talk, who is in a channel's call.

## 7. Version 1.0
- One command in a terminal installs the client or the server: `install.sh` for macOS and Linux, `install.ps1` for Windows.
  No signed binaries needed, so this comes first, with the alpha. The script checks each download against a signed list
  of checksums, needs no administrator rights, and can also update and uninstall.
- Safe updates: back up, update, check that the server is healthy, and go back to the old version and data if it isn't.
- A download page on GitHub Pages, until there is a domain.
- Signed installers and updates; reproducible builds, so anyone can check a download against the source.
- Open specification 1.0, test vectors and a conformance suite for other people's clients.
- An outside security review if we can get one, and a written threat model.

## 8. Private links between orgs
- Two owners exchange a connection invite. Their servers talk directly, over their own domains, or the relay.
- Each side chooses what is allowed: messages, calls, files, who is visible.
- Oniontato's servers are not involved.

## 9. The public mesh
- The website lists groups that orgs can join. Orgs in the same group can reach each other's opted-in members.
- Network membership: registration, signed certificates, revocation, abuse reports.

## Alongside, after 1.0: phones
Android and iOS: push, native ringing, background calls. It needs its own plan, because home servers can't send push
notifications without a gateway that holds the Apple and Google keys.

## Later, undecided
Tor hosting · Org-wide encryption switch · message history for newly linked devices · bots and webhooks · hiding the sender from the server.
