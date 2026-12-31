# Releasing

Releases are built by GitHub and signed on the owner's own computer. No signing key is ever given to GitHub.

A release holds the archives, `install.sh`, `install.ps1` and three files about them: `SHA256SUMS` (the version, the
date, and each file's SHA-256), `SHA256SUMS.sig` (Ed25519, in `ssh-keygen -Y` form) and `SHA256SUMS.hybrid` (Ed25519
and ML-DSA-65).

## What a signature proves

- A first install trusts the web page the command was copied from. Somebody who can change that page or the GitHub
  account can change the command, the script and its key together.
- An update through the installed copy is accepted only with both signatures of the keys that copy holds. A stolen
  page or account can't give installed copies anything.
- The installer refuses a release older than the installed one unless asked for by number. A site that goes on
  offering an old release can't be told apart from no new release: the release date is printed, so look at it.
- Signing trusts GitHub's builders: you sign what they made. `sign-release.sh` checks that the draft holds exactly what
  the run's log says it built, which catches files swapped afterwards, not a builder that lies. To trust no builder,
  build the archives yourself (below). Builds are not reproducible yet.

## Once: the keys

1. Make both keys, somewhere that is backed up and not in the repository, each with its own passphrase:

       mkdir -m 700 ~/oniontato-keys
       ssh-keygen -t ed25519 -C oniontato-release -f ~/oniontato-keys/release
       cargo run --release -p oniontato-release -- keygen ~/oniontato-keys/release.hybrid

2. Put the public halves in place of `@SSH_KEY@` (the line in `~/oniontato-keys/release.pub`, without the comment) in
   `scripts/install.sh`, `scripts/install.ps1` and `site/index.html`, and in place of `@HYBRID_KEY@` (what `keygen`
   printed) in the two scripts. Write the Ed25519 line under "The release key" below, too.
3. Keep a second copy of both private keys and passphrases away from this computer. Losing them means that everybody
   has to install again from the web page.

## The release key

Not made yet.

## Each release

1. Set the new `version` under `[workspace.package]` in `Cargo.toml`, run `cargo check` so that `Cargo.lock` follows,
   commit and push. Versions are three numbers.
2. On GitHub: Actions, Release, Run workflow. Note the run's number from its address (`.../actions/runs/<run id>`).
3. When it has succeeded:

       scripts/sign-release.sh <run id> ~/oniontato-keys/release ~/oniontato-keys/release.hybrid

   It refuses a commit that is not on `origin/main`. Read what it shows before typing `sign`: the version, the
   commit, every file.
4. On the draft's page: write the notes and publish. **Not as a pre-release**: the installers take the "latest"
   release, and pre-releases are never that.
5. Try it on a computer: the command from the download page, then `--update` on one that had the release before.

To run the workflow again for the same version, delete the draft first.

## Building the archives yourself

On each system, at the release's commit (a Mac needs `cargo parallax` 0.12, Linux the libraries `release.yml`
installs):

    python3 scripts/package.py

Gather every `dist/` into one folder, without their `SHA256SUMS`, then sign and upload:

    cargo run --release -p oniontato-release -- list <version> <YYYY-MM-DD> folder/* > SHA256SUMS
    ssh-keygen -Y sign -n oniontato-release -f ~/oniontato-keys/release SHA256SUMS
    cargo run --release -p oniontato-release -- sign ~/oniontato-keys/release.hybrid SHA256SUMS SHA256SUMS.hybrid
    gh release create v<version> --draft folder/* SHA256SUMS SHA256SUMS.sig SHA256SUMS.hybrid

## Changing the keys

Installed copies accept only the keys they hold, so the new keys travel in a release signed with the old ones.

1. Make the new keys. Put their public halves in the two scripts and `site/index.html`, as above.
2. Release a new version as usual, but **sign it with the old keys**. This is the bridge. Name its number in its notes
   and in the notes of the releases after it.
3. Release the next version, signed with the new keys.
4. Only now update the download page (below), since its command installs the newest release.

Whoever updates through the bridge moves over without noticing. Whoever skipped it is told so by the installer, and
installs the bridge by number: `--version <bridge>`, then `--update`.

If a key is lost or stolen there is no bridge to trust: make new keys, release with them, and tell people to run the
command from the download page again. A stolen key can sign anything installed copies will accept until they do.

## The download page and the invite page

They are the folder `site/`, plain files. Once, and after each change to it:

    git subtree push --prefix site origin gh-pages

The first time, on GitHub: Settings, Pages, deploy from the branch `gh-pages`, folder `/`. The pages are then at
`https://xuckless.github.io/oniontato/`. Look at both, and only then set `SITE_IS_UP` to `true` in
`crates/protocol/src/invite.rs`: from that release on, the dashboard offers invite links that open the invite page.

For a domain later, change `SITE` in the same file. Links made before it keep working only if the old address does.
