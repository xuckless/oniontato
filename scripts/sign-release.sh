#!/bin/sh
# Signs a draft release on the owner's own computer, after showing what it signs.
#
#   scripts/sign-release.sh <run id> <ssh key file> <hybrid key file>
#
# The run id is that of the Release workflow run which made the draft. Needs `gh` (signed in), cargo, ssh-keygen.
sign_release() {
    set -eu
    die() {
        printf 'sign-release: %s\n' "$*" >&2
        exit 1
    }
    [ $# -eq 3 ] || die 'usage: scripts/sign-release.sh <run id> <ssh key file> <hybrid key file>'
    run=$1 ssh_key=$2 hybrid_key=$3
    [ -f "$ssh_key" ] && [ -f "$hybrid_key" ] || die 'a key file is missing.'
    # This goes on from the repository's folder.
    case $ssh_key in /*) ;; *) ssh_key=$PWD/$ssh_key ;; esac
    case $hybrid_key in /*) ;; *) hybrid_key=$PWD/$hybrid_key ;; esac
    cd "$(dirname "$0")/.."

    work=$(mktemp -d)
    # The tool turns echo off while it asks; an interrupt must not leave it off.
    trap 'stty echo 2>/dev/null || true; rm -rf "$work"' EXIT
    trap 'exit 1' INT TERM HUP
    mkdir "$work/draft" "$work/published"

    info=$(gh run view "$run" --json workflowName,conclusion,headSha --jq '.workflowName + " " + .conclusion + " " + .headSha')
    commit=${info##* }
    [ "$info" = "Release success $commit" ] || die "run $run is not a Release run that succeeded."
    gh run view "$run" --log >"$work/log"
    built=$(sed -n 's/.*RELEASE \([0-9][0-9.]*\) \([0-9a-f]\{40\}\)$/\1 \2/p' "$work/log" | tail -1)
    version=${built% *}
    [ "${built#* }" = "$commit" ] || die "the log of run $run does not name its own commit."
    sed -n 's/.*SUM \([0-9a-f]\{64\}  [A-Za-z0-9._-]*\)$/\1/p' "$work/log" | sort >"$work/logged"
    [ -s "$work/logged" ] || die "run $run printed no sums."

    [ "$(gh release view "v$version" --json isDraft --jq .isDraft)" = true ] || die "v$version is not a draft."
    gh release download "v$version" --dir "$work/draft"
    for file in "$work"/draft/*; do
        case ${file##*/} in SHA256SUMS*) die "the draft already holds ${file##*/}. Delete it from the draft first." ;; esac
    done
    if command -v sha256sum >/dev/null 2>&1; then sum=sha256sum; else sum='shasum -a 256'; fi
    (cd "$work/draft" && $sum -- * | sort) >"$work/downloaded"
    if ! cmp -s "$work/logged" "$work/downloaded"; then
        printf '\nWhat the run built:\n' >&2
        cat "$work/logged" >&2
        printf '\nWhat the draft holds:\n' >&2
        cat "$work/downloaded" >&2
        die 'the draft does not hold exactly what the run built. Nothing was signed. Find out why before anything else.'
    fi

    # Only what is on main is released: a run can be started on any branch.
    git fetch --quiet origin '+refs/heads/main:refs/remotes/origin/main' ||
        die 'could not fetch main from origin, so the commit can not be checked. Nothing was signed.'
    git merge-base --is-ancestor "$commit" origin/main 2>/dev/null ||
        die "commit $commit is not on origin/main. Nothing was signed."

    printf '\nOniontato %s\ncommit  %s\n' "$version" "$commit"
    git log -1 --format='        %ad  %an: %s' --date=short "$commit"
    printf 'run     %s\n\n' "$run"
    cat "$work/downloaded"
    printf '\nType sign to sign these files: '
    read -r answer
    [ "$answer" = sign ] || die 'nothing was signed.'

    cargo build --quiet --release --locked -p oniontato-release
    target=$(cargo metadata --format-version 1 --no-deps | sed 's/.*"target_directory":"\([^"]*\)".*/\1/')
    tool=$target/release/oniontato-release
    list=$work/SHA256SUMS
    "$tool" list "$version" "$(date -u +%Y-%m-%d)" "$work"/draft/* >"$list"

    ssh-keygen -q -Y sign -n oniontato-release -f "$ssh_key" "$list"
    "$tool" sign "$hybrid_key" "$list" "$work/SHA256SUMS.hybrid"

    # Installed copies hold the keys of the release before this one, so it is those that must accept it. In the first
    # release ever, there is only this one's own installer.
    if ! gh release download --pattern install.sh --dir "$work/published" 2>/dev/null; then
        printf 'No release is published yet: checking against this draft'"'"'s own installer.\n'
        cp "$work/draft/install.sh" "$work/published/install.sh"
    fi
    key_of() { sed -n "s/^ *$1='\(.*\)'$/\1/p" "$work/published/install.sh"; }
    printf 'oniontato %s\n' "$(key_of ssh_key)" >"$work/signers"
    ssh-keygen -Y verify -f "$work/signers" -I oniontato -n oniontato-release -s "$list.sig" <"$list" >/dev/null ||
        die 'installed copies would refuse this: it is not signed with the key they hold. Nothing was uploaded.'
    "$tool" verify "$(key_of hybrid_key)" "$list" "$work/SHA256SUMS.hybrid" >/dev/null ||
        die 'installed copies would refuse the post-quantum signature. Nothing was uploaded.'

    gh release upload "v$version" "$list" "$list.sig" "$work/SHA256SUMS.hybrid"
    printf '\nSigned and uploaded. Look at the draft, then publish it yourself (not as a pre-release).\n'
}
sign_release "$@"
