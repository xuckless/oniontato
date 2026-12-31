# Licences

Each part has its own licence. The full texts are in [`licenses/`](licenses), and each crate and app carries a copy in its
`LICENSE` file. [`LICENSE`](LICENSE) (AGPL-3.0) covers everything not listed here.

| Folder | What | Licence (SPDX) |
|---|---|---|
| `crates/server` | Server | [AGPL-3.0-only](licenses/AGPL-3.0.txt) |
| `crates/relay` | Relay, later the network registry | AGPL-3.0-only |
| `apps/client` | Client app | [MPL-2.0](licenses/MPL-2.0.txt) |
| `apps/dashboard` | Server dashboard | MPL-2.0 |
| `crates/ui-kit` | Theme and widgets | MPL-2.0 |
| `crates/protocol` | Wire types and `.proto` files | [Apache-2.0](licenses/Apache-2.0.txt) |
| `crates/crypto` | Identity, MLS, file encryption | Apache-2.0 |
| `crates/policy` | Org settings | Apache-2.0 |
| `crates/client-core` | Client without an interface | Apache-2.0 |
| `crates/admin-api` | Dashboard API types | Apache-2.0 |
| `crates/media` | Call media | Apache-2.0 |
| `crates/tunnel` | Home server to relay connection | Apache-2.0 |
| `spec/` | Specification text | [CC BY 4.0](licenses/CC-BY-4.0.txt) |
| `app/`, `server/`, `protocol/` | The earlier Flutter and Zig code, until removed | AGPL-3.0 |

## Rules

- Only `crates/server` and `crates/relay` may depend on the AGPL crates. Apache-2.0 and MPL-2.0 code can go into the server;
  the reverse can't. `apps/dashboard` starts the server as a child process instead of linking it. Tests may link it, so a
  test binary built from another crate is AGPL-3.0 as a whole and must not be distributed under that crate's licence.
- MPL files never carry the "Incompatible With Secondary Licenses" notice.
- Dependencies: see the allow list in [`deny.toml`](deny.toml).
- **The name "Oniontato" and the logo (`assets/brand`) are not licensed.** A fork must use its own.
- Contributions come in under the licence of the folder they change ([CONTRIBUTING.md](CONTRIBUTING.md)).

This page is a summary, not legal advice.
