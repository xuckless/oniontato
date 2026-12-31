# Oniontato v2: self-hosted orgs (2026-12-30)

Mostly built; the roadmap says what isn't. Decided by the owner: Parallax UI, Rust server, per-channel encryption opt-out, split licences, own domain
plus an Oniontato relay. Points marked **OPEN** are not decided. Order of work: [roadmap.md](roadmap.md).

## Shape

```
 Oniontato Server (someone's PC, home server or VPS)      Oniontato client
 ┌───────────────────────────────────────────┐            ┌──────────────────────────┐
 │ dashboard (Parallax window + tray, or the │            │ org │ people &  │ chat   │
 │ same UI in a browser when headless)       │  domain /  │ band│ channels  │ + call │
 │ API · mailbox · files · policy · calls    │◄─ tunnel ─►│     │           │        │
 │ SQLite + a folder of blobs                │            │ one socket per org        │
 └───────────────────────────────────────────┘            └──────────────────────────┘
```

- A **server** hosts one or more **orgs**. Every table and frame carries an org id from day one.
- An **account belongs to one org**. The same person in two orgs has two usernames and two unlinked keys. The client
  holds them side by side; linking a new device carries all of them in one bundle.
- **No traffic between orgs.** Addresses are already written `username.org.<server host>` so federation can be added.
- Roles: server owner, org owner, admin, moderator, member, guest.

## Client layout

1. Org band (far left): one icon per org, unread and mention badges, a "+" to join by invite link or QR.
2. List: search, channels, group chats, direct messages, people with presence.
3. Conversation: messages, composer, call and video buttons; optional member panel on the right.

Narrow windows show one pane at a time. Calls open in their own window.

The **web client** is served by a server for its own orgs only: its CSP and the server's Origin check keep it on one
origin. Joining orgs on several servers needs the desktop app.

## Reaching a computer at home

| Way | Chat, files | Calls | Notes |
|---|---|---|---|
| Own domain + forwarded port | yes | yes | Automatic Let's Encrypt certificate. Not possible behind carrier NAT |
| Oniontato relay: `org.<project domain>` | yes | peer to peer, never through this relay: calls work only where devices reach each other | For orgs without a domain. The project pays for the traffic |

An org can use both at once.

**How the relay works.** The home server opens an outgoing connection to the relay and keeps it. The relay reads only the
host name in the TLS handshake and passes the encrypted bytes on; the certificate's private key stays on the home server.
Whoever controls the domain could in theory issue themselves another certificate, so invite links also carry the hash of
the server's own keys and clients check it. The relay does see IP addresses, times and sizes.

That connection is QUIC where UDP gets through, so that a packet lost on a home's Wi-Fi holds up one visitor and not all
of them, and else TLS over TCP, which is tried after two seconds. Visitors come over TCP either way. Whoever runs a relay
opens its port for both TCP and UDP.

An invite link can list several addresses for one server (domain, the owner's own, relay). The client tries them in
order. A signed-in app is told where the server is reached now, keeps the new addresses ahead of the old ones and falls
back on those. If every address it knows has stopped working, it looks in the public directory, below.

### The app over QUIC

A server also takes the app over QUIC, on the UDP port with its HTTPS port's number. Every QUIC stream carries what a
TCP connection would, so routes, limits, the bandwidth cap and the address lists are the same, and the address lists
follow a connection that moves to another network. When greeted over TCP, the server offers the port in an answer signed
for that greeting. The app then opens a QUIC connection when a file first needs it, and again after the server has
closed it for carrying nothing; what is asked for before it is up goes over TCP. Its socket moves over from the next
connection, greeting over both and going on with whichever answers. TCP is there all the while: where UDP never passes,
the app behaves as before, and leaves file transfers on TCP for a minute after each failed try. Where UDP dies, what was
under way waits up to 20 seconds. The certificate is held to the same rule as over TCP; nothing is
resumed and no data goes before the handshake is done.

The offer is made only to an app that came straight here: not through the relay, a tunnel or a proxy. At the router's
address it names the UDP port the router gave, and there is none while the router gives none (below). Whoever forwards
the HTTPS port by hand forwards UDP with it to get QUIC. The dashboard stays on TCP, and so does the certificate authority's check. A server whose call port has the HTTPS
port's number serves no QUIC.

### Without a domain

A server with no certificate of its own makes one and keeps it in its data folder. No authority vouches for it, so the
app accepts it only at an IP address, and only so: it notes the certificate, says `Hello` and nothing else, and goes on
only if the server's signed answer, under the key pinned by the invite, names that very certificate. File transfers then
accept that certificate and no other. The handshake's signature is checked as always, and no setting or link loosens
this. A name with an unknown certificate is refused. The admin API is never opened to another computer by this
certificate.

**Who gets an answer under it.** Only this computer (and a proxy the owner named), until the owner chooses a way that
needs others: *Only my home network*, or people anywhere through the router's port (`direct` in the server's settings,
off by default, set by the click *People anywhere*). Until then a connection from another computer is closed before TLS, and its QUIC gets no answer,
also on a machine with a public address. A server with a domain, certificate files or a proxy of its own doesn't go by this.

### The public directory

While the host lets people in by a way the server keeps open (a tunnel, or the router's port), the server posts where it
is reached in the BitTorrent DHT: a public network anyone can join, with nobody of ours in it. An owner's domain or proxy
alone posts nothing.

**One entry for each holder.** Whoever may find the server has an entry of their own (BEP44, one fixed size: the
addresses and a time), sealed with one key and signed with another, both made from two secrets the server keeps. Taking
the right away is to stop posting that entry. Nobody else's keys change, so whoever stays finds the server however long
they were away and however many others were removed meanwhile.

| Entry | Who is given it | Posted while |
|---|---|---|
| a device, also one waiting to be let in | that device | not signed out, its member not removed, banned or suspended, and seen in the last 90 days |
| an invite | whoever gets its link | not revoked, expired or used up, and its maker not removed, banned or suspended |
| an org's links without an invite | signed-in apps | always; the key changes whenever someone is removed, banned, suspended or signed out |
| a recovery kit | the device making the kit | the member is not removed, banned or suspended |

So after someone is removed or banned, or a device is signed out, nothing newer is posted under the keys they hold, and
the last entry fades within hours. At most 1000 entries are posted, the org's links first and then those seen or made
most recently. An org that keeps no "last seen" has no 90 days. Apps and servers from before this don't find each other
through the directory; the addresses they know work as before.

A new or changed entry is posted at once, one start a second at most; after that each is posted again every hour, the
posts spread over the hour. When the addresses change all are posted anew: a minute at 50 entries, about 17 minutes at
1000. One post took about 47 KB of traffic (121 packets) on a stand-in network of 20 nodes; the public network's lookups
go further, so expect more. At that figure 30 entries are about 1.4 MB an hour and 1000 about 47 MB. When the host stops
letting people in, nothing more is posted.

Both halves of what is needed to find and read an entry reach its holder over the signed-in connection, in the invite
link or in the recovery kit. A kit made while the server can't be reached holds the making device's own keys instead,
which stop when that device is signed out. An app asks only when every address it knows has failed, at once and then
ever more rarely, only asks and never serves, and forgets the network afterwards.

**The host decides.** *Keep invites working when the address changes* is on by default, shown with its cost before the
click (`keep_address_private` in the server's settings). It matters most with a tunnel: a host may pick Cloudflare's
tunnel so that nobody learns the home address, and posting would undo that, since the directory's computers see the
poster's address and whoever holds an entry's keys can look for it there. Off, nothing is posted and no invite or
session says where to look.

**The app's privacy level.** At *Private* the app looks nothing up by itself, as it fetches no previews and downloads
nothing by itself; the person can start a look, and is told what it shows.

**The entry is only a hint.** Its signature (Ed25519) is not post-quantum. Nothing is believed because of it: an address
from it is held to the same rules as one from a link, and the server's answer under the key pinned by the invite decides.

**What others learn.**

- Nodes of the network see an entry's key, its size, and the internet address of whoever posts it or asks for it. So
  the server's home address is known to them as the poster, and an app's as an asker.
- Whoever watches much of the network can count the entries posted from one address, so learn roughly how many devices
  and open invites a server has, and can tell which of those entries a device asked for.
- A holder can read their own entry only. Someone removed still knows the address they had, which stays theirs until it
  changes; a domain never does. They still find the server through an invite somebody else gave them, while it is open,
  and as a member of another org on the same server. Someone who had gathered other entries' public keys beforehand, by
  running very many nodes, could watch who posts them.
- A device that asked for a kit's keys and was signed out afterwards still has them. It also holds the account key, with
  which it can ask to be let in again. Removing or banning the member ends the entry.
- A removed app whose server has moved since shows that it can't connect, and isn't told why.
- A restored backup brings back the people removed since it was made (the restore screen says so), and their entries
  with them.

### The router's port

*People anywhere* is one click with two ways, tried in order: the router's port, and while the router gives none the free
Cloudflare quick tunnel, started by itself. The host is told both, and what each shows to whom, before clicking. The
tunnel goes again if the router opens later; *Ask the router again* tries.

With `direct = "router"` the server asks the home router to open two ports: its HTTPS port (TCP) and the call port (UDP).
Then, if the server serves QUIC, it asks once more, for UDP on the HTTPS port. That third one is optional: refused,
unanswered, or lost at two renewals in a row, the way in stays as it is and apps come over TCP there.
It asks over PCP, NAT-PMP or UPnP, and only the router that the computer's traffic leaves by. It only ever asks for a
mapping with a lease of one hour, renews it, and gives it back when the server stops. It never reads or changes another
setting, needs no password for the router's settings page, and replaces nobody's mapping. It asks a few times within
seconds and then stops until the computer is on another network or the host asks again.

The outcome is one of: opened; no answer; refused; the home shares its address (the router's own address is private, in
100.64/10, or another than the public directory sees). The first two ports open or neither does. IPv6 is left out: the server
listens on IPv4 only.

While the ports are open the server renews both and reads the address again every two minutes, so a home whose address
changes is followed within that time, and a router that restarted is told again. One failed check is repeated before
anything is taken back.

Limits: IPv4 only. A router that answers UPnP searches only when they are sent to the whole network reads as "no
answer", since the server asks the router alone.

While it is open, the outside address is one of the server's addresses, and calls are offered the relay at both its home
and its outside address. An invite lists the outside address first, then the one on the home network, then the tunnel's.

The port counts as **online** only once a request to the outside address went out and came back. Many routers don't let a
home reach its own outside address, so a check that fails says nothing: the dashboard says "The router opened the port.
Not checked from outside." and offers the tunnel.

### Behind your own tunnel or proxy

The owner enters the address people use (`public_origins`). `https://` anywhere; `http://` only for this computer and a
tailnet (`100.64.0.0/10`, `fd7a:115c:a1e0::/48`, `*.ts.net`). Apps hold every address to the same rule.

An app says which address it dialled, and the server signs that back only for an address of its own: its domain, the ones
entered here, the relay's name, this computer or a tailnet. So a server can't be passed off at someone else's address.
A way in that isn't listed is refused, and an old address that should keep working after a change stays listed.

| Way in | Enter | Chat, files | Calls | Who besides the org can see what passes |
|---|---|---|---|---|
| Cloudflare Tunnel | its `https://` address | yes | only where devices reach each other | Cloudflare, which ends TLS |
| ngrok, `https` endpoint | its `https://` address | yes | only where devices reach each other | ngrok, which ends TLS |
| Tailscale, direct | `http://<machine>.<tailnet>.ts.net:8443` | yes | yes, to those on the tailnet | nobody: the tailnet is encrypted end to end |
| Tailscale `serve` | the `https://….ts.net` address | yes | yes without a `domain` set, the call port being reached over the tailnet | nobody: TLS ends on the server's computer |
| Tailscale `funnel` | the `https://….ts.net` address | yes | only where devices reach each other | nobody reads it: TLS ends on the server's computer |
| Caddy, nginx | your `https://` name | yes | yes if UDP `call_port` also reaches the server | whoever runs the proxy |

"Only where devices reach each other": an HTTP tunnel carries no UDP, so there is no STUN or TURN. Devices on one
network or with public addresses connect; most pairs behind two home routers don't. A call the org or a person routes
through the server doesn't connect.

Tried for real on 2026-12-31, from Linux: a Cloudflare quick tunnel (joining, a message, a 5 MB file, two and a half quiet
minutes, the admin API refused). The other ways are tested only against an imitation.

**What a provider that ends TLS sees** (Cloudflare, ngrok, a proxy someone else runs): who connects from where and when,
sizes, names, topics, profiles, everything in server-readable channels, invite codes and session tokens. With a token
or a code it can do what that member or invitee could. It can't read end-to-end encrypted content, and it can't pass for
the server, whose key the apps hold. Cloudflare Access, a bot challenge or any sign-in page in front of the address
blocks the app.

**Who a visitor is.** A proxy that reaches the server over 127.0.0.1 is recognised by the forwarding headers it adds;
any other (a container, or one using the server's network address) only if the owner names its IP (`proxy`). Only the last `X-Forwarded-For` entry counts. Visitors through a
proxy never reach the admin API, and the server signs no certificate for them. Two things are the owner's to get right:

- The proxy must add `X-Forwarded-For`. One that passes a visitor's own header on unchanged lets the visitor choose the
  address the limits and address lists go by; one that adds nothing makes everyone this computer to them.
- nginx by default does both wrong and refuses file parts. It needs `proxy_set_header Host $host;`,
  `proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;`, the WebSocket `Upgrade` and `Connection` headers with
  `proxy_http_version 1.1;`, and `client_max_body_size 2m;`.

**The certificate check is weaker with a proxy.** A directly connected app refuses a certificate the server didn't sign
for. For a proxied connection the server signs none, so whoever holds another certificate the app trusts for one of the
server's names can relay the app through the proxy unnoticed. They see what a provider above sees.

## Calls

Calls are a mesh: each device sends its sound and pictures straight to each of the others, or through the org's server
where they can't reach each other or the level or the org says so. The server is STUN and TURN itself.

- **One UDP port** (`call_port`, 3478 unless changed) has to reach the server, over IPv4. No range of ports.
- **Relayed media passes only between members of the same call.** It is handed over inside the server: no other port is
  opened and nothing is sent to an address that a client names. Leaving the call closes the way through.
- **Sound and pictures are encrypted frame by frame** with keys of the conversation's group, on top of WebRTC's own
  encryption. A frame that doesn't open is dropped. When the group changes, the last key still opens for 5 seconds.
- **An org reached only through the Oniontato relay has no STUN or TURN.** Its calls connect only where the devices can
  reach each other directly. The relay never carries calls.
- **What "tell the person captured" can't promise.** The notice is sent by the app of whoever takes the picture. A
  modified app sends none, and no app notices a screenshot, a screen recorder or a camera pointed at the screen. Turning
  capture off only removes the button from honest apps.

**What is sent follows the call**, in the app, with nothing negotiated anew (`crates/media/src/ladder.rs`):

| Others in the call | Camera | Camera, relayed | Camera while you share your screen | Shared screen |
|---|---|---|---|---|
| 1 | as large as the line gives, 2 Mbit/s at most | same | 360 lines | 10 fps |
| 2-3 | 540 lines, 24 fps | 360 lines, 24 fps | 180 lines | 8 fps |
| 4 and more | 360 lines, 24 fps, fewer bits | 180 lines, 15 fps | 180 lines | 5 fps |

- The org's resolution and frame rate caps still hold. A shared screen keeps its size and gives up frames.
- **Behind the line or the computer**, a device in a call of three or more steps its camera down (to 180 lines at 10 fps
  at the lowest) when most of its connections have been behind for 6 seconds: allotted under 70% of the planned bitrate,
  or, by libwebrtc's own word, held back by the processor. It tries a step up after 30 quiet seconds, and waits twice as
  long after a step that did not hold. So after a bad spell the full picture can take two minutes to come back. With two
  people libwebrtc bends the picture itself.
- **What nobody looks at is not sent.** An app whose call window is minimised or covered, or that does not show a
  picture, tells its sender, sealed like every call signal. **The sender's app therefore learns whether you have its
  picture on screen.** That is new knowledge for the members of the call, not for the server. It is shown nowhere, but a
  changed app could show it. An app that does not know the signal goes on sending.
- **Pictures travel only as VP8, VP9 or AV1** (VP8 first), which are offered free of patent fees. H.264 and H.265 are
  struck from every description, sent and received, so an app from before and a current one settle on VP8. The library
  still contains their code: taking it out of what we ship is a separate step.
- **Calls do not offer the loudness of each packet** (an RTP header outside every encryption, from which whoever relays
  could tell who speaks), and sound has a constant bitrate. Sizes and timing still show that a call goes on, and when a
  camera or screen is sent.

**Measured, today's mesh before this and after.** All people ran on **one computer** (12 cores), each in its own network
namespace with a shaped line: 20 ms one way, 0.25% loss each way. The picture was a synthetic 720p one. No Wi-Fi, NAT,
relay, camera or speakers. Upload is each person's, in Mbit/s; delays are medians in ms.

| People, upload line | Picture received | Upload | Sound delay | Picture delay |
|---|---|---|---|---|
| 2, 3-40 | 540p30, unchanged | 2.6-3.6, unchanged | 50-148, unchanged | 79-208, unchanged |
| 4, 10 | 540p30 -> 360p24 | 8.2 -> 3.6 | 113 -> 61 | 156 -> 91 |
| 6, 10 | 264p30 -> 360p24 | 8.9 -> 4.0 | 108 -> 74 | 145 -> 99 |
| 8, 3 | 180p29 -> 180p19 | 2.8 -> 2.5 | 104 -> 113 | 1028 -> 215 |
| 8, 5 | 180p30 -> 360p24 | 4.7 -> 4.5 | 107 -> 113 | 269 -> 166 |
| 8, 10 | 180p30 -> 360p24 | 7.2 -> 5.6 | 75 -> 70 | 112 -> 112 |
| 8, 40 | 180p30 -> 360p24 | 7.9 -> 5.7 | 95 -> 54 | 107 -> 78 |
| 8, 10, one screen | camera 180 -> 360, screen 1080 both | 7.6 -> 5.6 | 93 -> 140 | 118 -> 130 |

With four people the 360 lines were measured at 700 kbit/s; since then direct calls of three and four start at 540 lines
and 1100 kbit/s, less than before this but not measured again. That comes to about 4.6 Mbit/s of upload for four.

A picture that is looked at again is there after 0.16-0.32 s. Relayed calls were not measured.

## Ideas taken from Tor Browser

| Tor Browser | Here |
|---|---|
| Security level: Standard, Safer, Safest | One slider instead of twenty switches, below |
| Each site is kept apart | Each org gets its own connection and its own unlinked keys, so keys don't link you across orgs (your IP address still can) |
| Circuit display | A small panel per org: how you're connected, what the server can see, whether messages are E2EE |
| New identity | "Lock and clear": closes connections, clears caches and decrypted content from memory, asks to unlock |
| Everyone looks alike | Generic device names, message sizes padded to fixed steps, no OS or version sent |
| Leaves no trace | Optional session-only mode for an org: nothing written to disk |

| Level | Connection | Calls | Previews, automatic downloads |
|---|---|---|---|
| Standard | direct | peer to peer allowed | on, as the org allows |
| Private | direct | always relayed, so other members don't see your IP | off |

The user's level can only be stricter than the org's policy, never looser.

**Not planned for now:** hosting or connecting over the Tor network (owner's decision, 2026-12-30).

**Brand.** Tor's name and onion logo are trademarks. Never use them in the product, and
keep our mark visibly different (a potato with a face, in a chat bubble).

## Stack

| Part | Choice | Why |
|---|---|---|
| Client UI | Parallax 0.12 | Owner's decision |
| Dashboard UI | Parallax: native window, and WASM for headless servers | One UI codebase |
| Server, relay | Rust (axum, rustls, rusqlite); replaces Anole | Anole's docs call Windows a development target and say to serve production from Linux. This server ships to Windows PCs |
| Crypto | OpenMLS core, kept; the flutter_rust_bridge layer goes | Already Rust |
| Protocol | The same `.proto` files, one shared crate | Client and server can't drift |
| Calls | libwebrtc (native), the browser's WebRTC (web), str0m (server SFU) | **Must be proven first**, see below |

SQLite, libwebrtc and some of the crypto are C, C++ or assembly inside crates, so this is "one Cargo build", not
literally pure Rust. `Cargo.lock` is committed; `cargo-deny` checks licences and advisories; the toolchain is pinned to
Parallax's (1.100).

```
crates/protocol   wire types              crates/client-core  store, sync, local database
crates/crypto     MLS, identity           crates/server       the server library and headless binary
crates/policy     org settings, typed     crates/relay        relay, later the registry
apps/client       apps/server-dashboard
spec/             the open specification  assets/brand
```

## Encryption

- Channels are end-to-end encrypted by default. Direct messages, group chats and calls always are.
- If the org's policy allows it, an owner may create **server-readable channels**: new members can read history, and the
  server can search and moderate.
- The mode is fixed when a channel is made and shown in its header. It never changes silently.
- **Between orgs, everything is E2EE.** A server-readable channel can't be shared with another org. Otherwise one
  owner's choice would expose the other org's members.
- An **org-wide switch is deferred**. If it ever comes, it can't cover direct messages with people in other orgs.

With E2EE, a new member or a newly linked device can't read older messages, and the server can't search or scan content.

### Against a quantum computer

Traffic recorded today may be opened by such a computer later. What stands against that:

| What | How it is protected | Holds against it |
|---|---|---|
| Messages, reactions and file keys | MLS with X-Wing (ML-KEM-768 and X25519 together) | yes |
| Linking a device, which carries the account's private key | HPKE with X-Wing | yes |
| Call sound and pictures | each frame AES-128-GCM under a key from MLS, one for each sending device and epoch, inside WebRTC's DTLS-SRTP (not counted on). The first bytes of a frame, which the codec needs, stay readable | yes, with 128-bit keys |
| App to server, server to relay, file transfers, dashboard | TLS with X25519MLKEM768 first; a peer that lacks it gets a classical exchange. Only for direct and relay connections: behind a tunnel or proxy that ends TLS, the handshake is the provider's | yes, between Oniontato's own programs |
| Stored records, files, backups, PIN | 256-bit symmetric keys; Argon2 | yes |
| The recovery kit file | XChaCha20-Poly1305 under Argon2id of a random 128-bit code | yes |
| Signatures of our own: account, device certificate, server key, sign-in, tunnel, call signals | Ed25519 and ML-DSA-65, and both must verify. Ids, invite links and safety numbers are hashes over both public keys | yes |
| Signatures inside MLS: which device sent a message or changed a group | Ed25519. The ML-DSA suite for MLS is still an IETF draft | **no** |
| Certificates of the web's authorities | classical. On a direct connection the server's own signature also covers the certificate | no, and not ours to change |

A member of a call can derive the other devices' frame keys, so the keys don't say which member sent a frame.

### The recovery kit

Optional. One file and a code bring a person's accounts back on a new device when every device of theirs is gone:
account keys, orgs, their addresses, where to look for a server that moved, usernames and whom the person verified. No messages, device keys, session tokens or
storage key. **Whoever has the file and the code can become that person.**

- **The file:** `oniontato-kit\n`, a version byte, a 16 byte salt, then XChaCha20-Poly1305 (24 byte nonce first) with
  all before the nonce as associated data. The plaintext is the length (u32, big endian), a protobuf of the accounts, and
  zeros up to a multiple of 4096. Known answers: `crates/crypto/tests-data/recovery-kit-v1.kit`.
- **The code:** 128 random bits as 26 Crockford base32 characters and 2 check characters (Reed-Solomon over GF(32):
  any one or two wrong characters are noticed), in 7 groups of 4. It is shown once and stored nowhere.
- **The key:** Argon2id, 64 MiB, 3 passes, 4 lanes, fixed by the version.
- **At the server:** the new device sends `Recover`: the account key signs the server, org, the connection's two nonces,
  the new device's id and whether the other devices are to be signed out. Approval of new devices, suspension, bans and
  the device limit hold; tries are limited by address, and by account once the signature holds; the audit log says so.
- **Who hears of it:** the person's devices that were there before, the admin asked to approve it, and contacts who
  verified the person. A device signed out by it says so and keeps its data.

**A kit can't be cancelled.** The account key never changes, so removing the new device, or changing anything else on the
server, leaves the kit able to add another. Only an admin suspending the account stops it, and restoring the account lets
the holder back in. What is left for the real person is then a new account under another username, since a removed
member's username is never reused.

**What changing the account key would need** (not built): a new account key, certified either by the old one (useless
against someone who holds it) or, on an admin's word that this is the person, by the org; the same member keeping their
name, roles and conversations under it; every device of theirs certified again and the rest dropped from all groups;
contacts told that the key changed and asked to compare safety numbers again; and the kit made anew.

### What Oniontato answers for, and what it doesn't

A hard line (owner's decision, 2026-12-31). Anything outside the first table is not promised, in the app or anywhere else.

| Oniontato answers for | Because |
|---|---|
| The server, the relay and the network can't read messages, files, reactions or calls in end-to-end encrypted conversations | Keys exist only on the members' devices |
| A message's author is the device that signed it, and only devices certified by a member's account key enter a group | Clients check it themselves; the server's word isn't enough |
| Message text, file keys and private keys are sealed in the app's own storage | The storage key is in the system's secret store |
| A server-readable channel always says so | The mode is fixed when the channel is made |

| Not covered | Whose it is |
|---|---|
| What the server must know: who is in the org and in which conversation, names, topics and profiles, who writes when, sizes, call times, IP addresses, and which devices were in a conversation lately (as long as undelivered messages are kept) | The org, which runs the server |
| Everything in a server-readable channel, files included: the org can read it | The org |
| The server's disk, its backups once copied elsewhere, and who has access to that computer | The org |
| A downloaded file: it is an ordinary, readable file, so that other apps can open it | The person and their device |
| An unlocked, stolen or infected device; screenshots; what a member copies or passes on; a modified client | The person |
| A contact whose safety number was never compared | The two people |
| A recovery kit and its code in someone else's hands | The person |

**How long data stays is the org's choice**, not Oniontato's: undelivered messages, readable history, files, audit and access logs each have
a setting in [org-settings.md](org-settings.md), and the app shows members the values that apply to them. A downloaded file stays on the
device until its message is deleted or expires, or the person leaves the conversation or signs out. A copy saved elsewhere is theirs.

## Licences

| Part | Licence |
|---|---|
| Server core, relay, network registry | AGPL-3.0-only |
| Client app and server dashboard UI | MPL-2.0 |
| `protocol`, `crypto`, `policy`, `client-core` | Apache-2.0 |
| `spec/` text | CC BY 4.0 |

- Apache-2.0 and MPL-2.0 code can go into the AGPL server. The reverse can't: **no client or library crate may depend on
  a server crate**. CI checks this, and `cargo-deny` checks every dependency's licence.
- MPL files never carry the "Incompatible With Secondary Licenses" notice; it would break use in the AGPL server.
- The licences don't cover the name and logo. A fork must use its own.
- Today's code stays AGPL-3.0 until it is ported. Not legal advice.

## Keeping impostor servers off the network

**What can't work:** letting in only "approved builds". The server runs on a computer we don't control and its source is
public, so a modified copy can claim to be the official one, and any secret inside a build can be copied out of it.

**What does work:** approve *servers*, not builds.

1. Each server makes an identity key on first start. Its address, invites and messages to other servers are tied to it, so
   nobody can pose as an existing org.
2. To use the relay or the public mesh, a server registers its key and gets a short-lived **membership certificate** that
   it must keep renewing. Unregistered servers are refused.
3. New members start with low limits, which rise with age and good behaviour. Abuse reports can end in revocation, and
   every connected org stops accepting that server within hours.
4. Servers treat each other as hostile: every message is checked against the spec, limited in rate, and end-to-end
   encrypted, so even an admitted bad server can only harm its own users and send spam until it is cut off.
5. For people downloading: official builds are signed and reproducible, and the updater accepts only our signature.

The result is the one asked for: someone who copies the code can run their own org, but can't join the network unless
admitted, and can be removed. Honest forks may register too.

## Connecting orgs (after 1.0)

| | Private link | Public mesh |
|---|---|---|
| Set up by | two owners exchanging an invite | joining a group listed on the Oniontato website |
| Trust from | each other's server keys | membership certificates |
| Oniontato's part | none | list, certificates, revocation |
| Address book | what each side allows | members who opted in; others by exact address only, if the org allows |

**Default route: directly between the two servers.** The relay carries mesh traffic only for orgs that have no other
address. Sending everything through Oniontato would be simpler, but it would show us who talks to whom, cost bandwidth for
every org, and take the whole mesh down with one outage.

Joining a group makes *connecting* automatic. A first message from a stranger in another org still arrives as a request
the person can accept or block.

**OPEN:** who runs the public groups and handles abuse; what the relay's free limits are; which domain.

## Open specification (`spec/`)

Numbered documents, RFC style (MUST, SHOULD), each with test vectors: 1 transport and frames · 2 identity, devices and
linking · 3 orgs, invites and roles · 4 messages and MLS use · 5 files · 6 calls · 7 org policy · 8 addresses, with
federation reserved. A conformance test suite runs against any server.
