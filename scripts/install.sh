#!/bin/sh
# Oniontato's installer for macOS and Linux: the app (`app`), or the server with its dashboard (`server`).
# It installs into your own home folder, never with sudo, and sends nothing about you anywhere.
#
# Everything is inside one function that the last line calls, so a download that was cut short runs nothing.
install_oniontato() {
    set -eu
    umask 022

    # Where releases are, and the keys a release must be signed with. A release that changes the keys is signed
    # with the old ones and carries this script with the new ones (docs/releasing.md).
    releases='https://github.com/xuckless/oniontato/releases'
    ssh_key='@SSH_KEY@'
    hybrid_key='@HYBRID_KEY@'

    usage='usage: install.sh app|server [--update] [--version X.Y.Z] [--uninstall [--delete-data]]

  app       the Oniontato app
  server    Oniontato Server: the dashboard and the server it runs

  --update        bring what is installed to the newest release
  --version X     install exactly that release, older ones included
  --uninstall     remove it; your data is kept unless you say otherwise
  --delete-data   with --uninstall: remove the data too, without asking'

    say() { printf '%s\n' "$*"; }
    die() {
        printf 'oniontato: %s\n' "$*" >&2
        exit 1
    }

    name='' action=install wanted='' delete_data=no
    while [ $# -gt 0 ]; do
        case $1 in
        app | server) name=$1 ;;
        --update) action=update ;;
        --uninstall) action=uninstall ;;
        --delete-data) delete_data=yes ;;
        --version)
            [ $# -gt 1 ] || die '--version needs a number, such as 1.2.3'
            wanted=$2
            shift
            ;;
        -h | --help)
            say "$usage"
            return 0
            ;;
        *) die "$1 is not understood.
$usage" ;;
        esac
        shift
    done
    [ -n "$name" ] || die "say what to install.
$usage"
    case ${HOME:-} in /*) ;; *) die 'HOME is not set to a folder.' ;; esac

    case $name in
    app)
        title='Oniontato' id=com.oniontato.oniontato program=oniontato
        ;;
    server)
        title='Oniontato Server' id=com.oniontato.dashboard program=oniontato-dashboard
        ;;
    esac

    system=$(uname -s)
    case $system in
    Linux)
        os=linux
        data_home=${XDG_DATA_HOME:-$HOME/.local/share}
        config_home=${XDG_CONFIG_HOME:-$HOME/.config}
        cache_home=${XDG_CACHE_HOME:-$HOME/.cache}
        dest=$data_home/oniontato/$name
        bundle=''
        data_folders="$data_home/$id
$config_home/$id
$cache_home/$id"
        start_file="$config_home/autostart/$title.desktop"
        ;;
    Darwin)
        os=macos
        support="$HOME/Library/Application Support"
        dest=$support/oniontato/$name
        bundle="$HOME/Applications/$title.app"
        data_folders="$support/$id
$HOME/Library/Caches/$id"
        start_file="$HOME/Library/LaunchAgents/$title.plist"
        ;;
    *) die "there is no Oniontato for $system here. On Windows use install.ps1." ;;
    esac
    case $(uname -m) in
    x86_64 | amd64) arch=x86_64 ;;
    arm64 | aarch64) arch=aarch64 ;;
    *) die "there is no Oniontato for this processor: $(uname -m)" ;;
    esac

    installed='' installed_date=''
    # An install that was stopped between its two renames: the old version goes back.
    for place in "$dest" ${bundle:+"$bundle"}; do
        if [ ! -e "$place" ] && [ -e "$place.old" ]; then mv "$place.old" "$place"; fi
    done
    if [ -f "$dest/VERSION" ]; then
        read -r installed installed_date <"$dest/VERSION" || true
    fi

    # Whether a program from this folder is running. Its files are not changed under it.
    running() {
        [ -d "$1" ] || return 1
        folder=$(cd "$1" && pwd -P)
        if [ "$os" = linux ]; then
            for exe in /proc/[0-9]*/exe; do
                case $(readlink "$exe" 2>/dev/null) in "$folder"/*) return 0 ;; esac
            done
            return 1
        fi
        ps -axo comm= | grep -F "$folder/" >/dev/null
    }
    stop_first() {
        if running "$dest" || { [ -n "$bundle" ] && running "$bundle"; }; then
            how='Quit it (from its tray icon, or its menu)'
            [ "$name" = server ] && how='Quit it from its tray icon, which stops the server cleanly (a server you started by hand: stop it)'
            die "$title is running. $how, then run this again. Nothing was changed."
        fi
    }

    if [ "$action" = uninstall ]; then
        [ -n "$installed" ] || {
            say "$title is not installed here. Nothing was changed."
            [ "$delete_data" = yes ] || return 0
        }
        stop_first
        say "This removes $title ${installed:-} from $dest${bundle:+ and $bundle}."
        if [ "$os" = linux ]; then
            rm -f "$data_home/applications/$id.desktop" "$data_home/applications/$id-handler.desktop" \
                "$data_home/icons/hicolor/scalable/apps/$id.svg"
            list=$config_home/mimeapps.list
            if [ -f "$list" ] && grep -q "=$id[.-]" "$list"; then
                sed "/^x-scheme-handler\/oniontato=$id[.-]/d" "$list" >"$list.new" && cat "$list.new" >"$list"
                rm -f "$list.new"
            fi
            if command -v update-desktop-database >/dev/null 2>&1 && [ -d "$data_home/applications" ]; then
                update-desktop-database "$data_home/applications" 2>/dev/null || true
            fi
        else
            register=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
            if [ -x "$register" ] && [ -d "$bundle" ]; then "$register" -u "$bundle" || true; fi
        fi
        # Start at login, only where it starts this copy.
        if [ -f "$start_file" ] && grep -qF "${bundle:-$dest}/" "$start_file"; then rm -f "$start_file"; fi
        if [ -n "$bundle" ] && [ -n "$installed" ]; then rm -rf "$bundle"; fi
        if [ -n "$installed" ]; then rm -rf "$dest"; fi

        if [ "$delete_data" = no ] && [ -t 1 ] && (exec </dev/tty) 2>/dev/null; then
            say "Your data is in:"
            say "$data_folders"
            if [ "$name" = server ]; then
                say "It is the server itself: every org, account and message kept on it. Deleting it can't be undone."
            else
                say "It is your accounts and messages on this computer. Deleting it can't be undone."
            fi
            printf 'Type delete to remove it too, or press Enter to keep it: '
            answer=''
            read -r answer </dev/tty || true
            [ "$answer" = delete ] && delete_data=yes
        fi
        if [ "$delete_data" = yes ]; then
            old_ifs=$IFS
            IFS='
'
            for folder in $data_folders; do rm -rf "$folder"; done
            IFS=$old_ifs
            say "$title and its data are removed."
        else
            say "$title is removed. Your data was kept, in:"
            say "$data_folders"
        fi
        return 0
    fi

    case $ssh_key in
    'ssh-ed25519 '*) ;;
    *) die 'this copy of the installer has no release key: nothing has been published with it yet.' ;;
    esac
    for tool in curl tar ssh-keygen awk; do
        command -v "$tool" >/dev/null 2>&1 ||
            die "$tool is needed and was not found. Install it and run this again (ssh-keygen comes with the OpenSSH client). Nothing was changed."
    done
    if command -v sha256sum >/dev/null 2>&1; then
        sha256() { sha256sum "$1" | awk '{print $1}'; }
    elif command -v shasum >/dev/null 2>&1; then
        sha256() { shasum -a 256 "$1" | awk '{print $1}'; }
    else
        die 'sha256sum or shasum is needed to check the download. Nothing was changed.'
    fi

    # Three numbers, compared as numbers.
    is_version() {
        case $1 in
        '' | *[!0-9.]* | .* | *. | *..* | *.*.*.* | *??????????*.* | *.*??????????*) return 1 ;;
        *.*.*) return 0 ;;
        *) return 1 ;;
        esac
    }
    older() {
        old_ifs=$IFS
        IFS=.
        # shellcheck disable=SC2086
        set -- $1 $2
        IFS=$old_ifs
        [ "$1" -ne "$4" ] && { [ "$1" -lt "$4" ]; return; }
        [ "$2" -ne "$5" ] && { [ "$2" -lt "$5" ]; return; }
        [ "$3" -lt "$6" ]
    }

    [ -z "$wanted" ] || is_version "$wanted" || die "$wanted is not a version, such as 1.2.3."
    [ "$action" != update ] || [ -n "$installed" ] || die "$title is not installed here, so there is nothing to update."
    stop_first

    if [ -n "$wanted" ]; then from=$releases/download/v$wanted; else from=$releases/latest/download; fi
    fetch() {
        case $releases in
        https:*) curl -fsSL --proto '=https' --proto-redir '=https' --retry 2 -o "$2" "$1" ;;
        *) curl -fsSL -o "$2" "$1" ;;
        esac
    }

    if [ -n "$installed" ]; then
        say "$title $installed (released $installed_date) is installed."
    fi
    say "Looking for ${wanted:-the newest release} at $releases ..."

    parent=${dest%/*}
    mkdir -p "$parent" ${bundle:+"${bundle%/*}"} || die "can't write to your home folder. Nothing was changed."
    stage=$(mktemp -d "$parent/.new.XXXXXX") || die "can't write to $parent. Nothing was changed."
    swapped=''
    # Whatever stops this, the version that was there is put back and nothing half done stays.
    leave() {
        status=$?
        old_ifs=$IFS
        IFS='
'
        for place in $swapped; do
            rm -rf "$place"
            if [ -e "$place.old" ]; then mv "$place.old" "$place"; fi
        done
        IFS=$old_ifs
        rm -rf "$stage"
        exit "$status"
    }
    trap leave EXIT
    trap 'exit 1' INT TERM HUP

    mkdir "$stage/dl" "$stage/files"
    dl=$stage/dl
    fetch "$from/SHA256SUMS" "$dl/SHA256SUMS" ||
        die "could not download the list of files for ${wanted:-the newest release}. Nothing was changed."

    claimed=$(awk 'NR == 1 && $1 == "oniontato" { print $2 }' "$dl/SHA256SUMS")
    if [ -z "$wanted" ] && [ -n "$installed" ] && [ "$claimed" = "$installed" ]; then
        say "$installed is what the site offers and what you have. Nothing was changed."
        return 0
    fi

    fetch "$from/SHA256SUMS.sig" "$dl/SHA256SUMS.sig" ||
        die 'could not download the signature. Nothing was changed.'
    printf 'oniontato %s\n' "$ssh_key" >"$dl/signers"
    unsigned="is not signed with the key this installer knows. Either somebody changed it, or the key was changed and
this installation missed the release that carries the new one: the releases page ($releases) names that
release; install it with --version, then update again. Nothing was changed."
    ssh-keygen -Y verify -f "$dl/signers" -I oniontato -n oniontato-release -s "$dl/SHA256SUMS.sig" \
        <"$dl/SHA256SUMS" >/dev/null 2>&1 || die "the list of files $unsigned"

    awk 'NR == 1 { if (NF != 3 || $1 != "oniontato" || $3 !~ /^[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$/) exit 1; next }
         NF != 2 || length($1) != 64 || $1 ~ /[^0-9a-f]/ || $0 != $1 "  " $2 { exit 1 }
         $2 ~ /[^A-Za-z0-9._-]/ || index($2, "..") || $2 == "." || seen[$2]++ { exit 1 }
         END { if (NR < 2) exit 1 }' "$dl/SHA256SUMS" ||
        die 'the list of files can not be read. Nothing was changed.'
    read -r _ version date <"$dl/SHA256SUMS"
    is_version "$version" || die "the list names a version that can't be read. Nothing was changed."
    # An update is checked a second time, by the program that is already here: Ed25519 and ML-DSA-65.
    if [ -n "$installed" ]; then
        [ -x "$dest/oniontato-release" ] ||
            die "$dest/oniontato-release is missing, so the update can't be checked. Uninstall (your data is kept) and install again."
        fetch "$from/SHA256SUMS.hybrid" "$dl/SHA256SUMS.hybrid" ||
            die 'could not download the second signature. Nothing was changed.'
        "$dest/oniontato-release" verify "$hybrid_key" "$dl/SHA256SUMS" "$dl/SHA256SUMS.hybrid" >/dev/null ||
            die "the list of files $unsigned"
    fi

    if [ -n "$wanted" ]; then
        [ "$version" = "$wanted" ] || die "asked for $wanted but was given the list of $version. Nothing was changed."
        if [ -n "$installed" ] && older "$version" "$installed"; then
            say "Note: $version is older than $installed. Data a newer version has written may not open in it."
        fi
    elif [ -n "$installed" ] && older "$version" "$installed"; then
        die "the site offers $version (released $date), older than the installed $installed. Nothing was changed. To go back on purpose: --version $version"
    fi

    archive=oniontato-$name-$version-$os-$arch.tar.gz
    say "$title $version, released $date. This will:"
    say "  download $archive and check it against the signed list"
    if [ -n "$bundle" ]; then
        say "  put the app at $bundle"
        say "  put this installer and its checking program in $dest"
    else
        say "  put it in $dest"
        say "  add a menu entry and icon$([ "$name" = app ] && printf %s ', and open oniontato:// links with it')"
    fi

    # The listed file, from this release, byte for byte.
    get() {
        expected=$(awk -v file="$1" '$2 == file { print $1 }' "$dl/SHA256SUMS")
        [ -n "$expected" ] || die "release $version has no $1: there is no build for this system. Nothing was changed."
        fetch "$releases/download/v$version/$1" "$dl/$1" || die "the download of $1 failed. Nothing was changed."
        [ "$(sha256 "$dl/$1")" = "$expected" ] ||
            die "$1 does not match the signed list: it was cut short or changed. Nothing was changed."
    }
    get "$archive"
    get install.sh

    tar -xzf "$dl/$archive" -C "$stage/files" || die 'could not unpack the download. Nothing was changed.'
    if [ -n "$bundle" ]; then
        binary="$stage/files/$title.app/Contents/MacOS/$program"
    else
        binary=$stage/files/$program
    fi
    [ -x "$binary" ] && [ -x "$stage/files/oniontato-release" ] ||
        die 'the download does not hold what it should. Nothing was changed.'
    if [ "$os" = linux ] && command -v ldd >/dev/null 2>&1; then
        missing=$(ldd "$binary" 2>&1 | grep 'not found' || true)
        [ -z "$missing" ] || die "this system lacks libraries that $title needs. Nothing was changed.
$missing"
    fi
    cp "$dl/install.sh" "$stage/files/install.sh"
    printf '%s %s\n' "$version" "$date" >"$stage/files/VERSION"

    stop_first
    # Renames only, so that each place holds the old version or the new one.
    put() {
        rm -rf "$2.old"
        if [ -e "$2" ]; then mv "$2" "$2.old"; fi
        swapped="$2
$swapped"
        mv "$1" "$2"
    }
    if [ -n "$bundle" ]; then put "$stage/files/$title.app" "$bundle"; fi
    put "$stage/files" "$dest"
    old_ifs=$IFS
    IFS='
'
    for place in $swapped; do rm -rf "$place.old"; done
    IFS=$old_ifs
    swapped=''

    # The new version is in place. What follows only tells the system about it.
    if [ "$os" = linux ]; then
        case $dest in
        *[\"\`\$\\%]*) say "No menu entry: the path $dest has a character a menu entry can't hold." ;;
        *)
            mkdir -p "$data_home/applications" "$data_home/icons/hicolor/scalable/apps"
            cp "$dest/icon.svg" "$data_home/icons/hicolor/scalable/apps/$id.svg"
            {
                printf '[Desktop Entry]\nType=Application\nName=%s\nIcon=%s\nTerminal=false\n' "$title" "$id"
                printf 'Categories=Network;\nStartupWMClass=%s\n' "$id"
                if [ "$name" = app ]; then
                    printf 'Exec="%s" %%u\nMimeType=x-scheme-handler/oniontato;\n' "$dest/$program"
                else
                    printf 'Exec="%s"\n' "$dest/$program"
                fi
            } >"$data_home/applications/$id.desktop"
            if [ "$name" = app ] && command -v xdg-mime >/dev/null 2>&1; then
                xdg-mime default "$id.desktop" x-scheme-handler/oniontato 2>/dev/null || true
            fi
            if command -v update-desktop-database >/dev/null 2>&1; then
                update-desktop-database "$data_home/applications" 2>/dev/null || true
            fi
            ;;
        esac
        start="open \"$title\" from your applications menu, or run \"$dest/$program\""
    else
        register=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
        if [ -x "$register" ]; then "$register" -f "$bundle" || true; fi
        start="open \"$title\" from the Applications folder in your home folder"
    fi

    say ""
    say "$title $version is installed. To start it, $start."
    say "Update:    sh \"$dest/install.sh\" $name --update"
    say "Uninstall: sh \"$dest/install.sh\" $name --uninstall"
}
install_oniontato "$@"
