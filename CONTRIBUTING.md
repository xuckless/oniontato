# Contributing

## Licence of your work

A contribution is licensed under the licence of the folder it changes ([LICENSES.md](LICENSES.md)). You keep your
copyright; there is no contributor licence agreement.

## Sign off every commit (DCO)

We use the [Developer Certificate of Origin 1.1](https://developercertificate.org/). Signing off says you wrote the change,
or otherwise have the right to submit it under that licence. Add the line with:

```sh
git commit -s        # adds: Signed-off-by: Your Name <you@example.com>
git rebase --signoff main   # for commits already made
```

Pull requests with commits that lack it are not merged.

## Before a pull request

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check                               # licences and advisories
python3 .github/scripts/licence-boundary.py    # nothing but the server and relay ships AGPL code
```

`cargo deny` is [cargo-deny](https://github.com/EmbarkStudios/cargo-deny): `cargo install cargo-deny --locked`.

## Rules of the code

- Read [the design](docs/architecture-v2.md) and [the build brief](docs/build-brief.md).
- No `unwrap` or `panic!` outside tests. No `unsafe`, except per block in `crates/media` with a SAFETY comment.
- Never log keys, tokens, invite codes, message text or file names.
- Tests wait on conditions, not sleeps, and each stays under a few seconds.
- A new dependency's licence must be in [`deny.toml`](deny.toml); its version goes in the root `Cargo.toml`.
- A change to what goes over the wire changes [`spec/`](spec) in the same pull request.
- Anything that lets the server learn more than it does today is a security change: say so in the pull request.

## Security problems

Please don't open a public issue for a vulnerability. Report it privately through the repository's **Security** tab.
