//! The two forms of an invite link, and `site/join/invite.js`, run in node, against the app's own format.

use std::process::Command;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use oniontato_protocol::{Directory, InviteLink, invite, prost::Message as _};

#[test]
fn both_forms_carry_the_same_code() {
    let web = format!("{}join/#abc", invite::SITE);
    for (link, code) in [
        ("oniontato://join/abc", Some("abc")),
        ("  oniontato://join/abc\n", Some("abc")),
        (web.as_str(), Some("abc")),
        ("https://elsewhere.example/oniontato/join/#abc", None),
        ("abc", None),
    ] {
        assert_eq!(invite::code(link), code, "{link:?}");
    }
    assert_eq!(invite::web("oniontato://join/abc"), Some(web));
    assert_eq!(invite::web("abc"), None);
}

/// What the page reads out of `hash`: `org|address address`, or `null`.
fn page_reads(hash: &str) -> String {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../site/join/invite.js");
    let run = "const read = require(process.argv[1]).readInvite(process.argv[2]);
        process.stdout.write(read ? `${read.org}|${read.addresses.join(' ')}` : 'null');";
    let done = Command::new("node")
        .args(["-e", run, "--", script, hash])
        .output()
        .expect("node is needed for this test");
    let problem = String::from_utf8_lossy(&done.stderr);
    assert!(done.status.success(), "{problem}");
    String::from_utf8_lossy(&done.stdout).into_owned()
}

fn code(change: impl FnOnce(&mut InviteLink)) -> String {
    let mut link = InviteLink {
        addresses: vec![
            "https://chat.example.org".into(),
            "http://[::1]:8443".into(),
        ],
        org: "farm-2".into(),
        code: "s3cret".into(),
        server_key: vec![7; 32].into(),
        directory: None,
    };
    change(&mut link);
    URL_SAFE_NO_PAD.encode(link.encode_to_vec())
}

#[test]
fn the_invite_page_reads_what_the_apps_write_and_nothing_odd() {
    let good = code(|_| {});
    let both = "farm-2|https://chat.example.org http://[::1]:8443";
    for (name, hash, read) in [
        ("as made", good.clone(), both),
        ("with its #", format!("#{good}"), both),
        (
            "with a directory",
            code(|l| l.directory = Some(Directory::default())),
            both,
        ),
        ("a long one", code(|l| l.code = "x".repeat(900)), both),
        ("no address", code(|l| l.addresses.clear()), "farm-2|"),
        ("nothing", String::new(), "null"),
        ("cut short", good[..good.len() - 9].to_owned(), "null"),
        ("not base64url", format!("{good}!"), "null"),
        ("padded", format!("{good}="), "null"),
        ("far too long", "A".repeat(4097), "null"),
        ("noise", "a".repeat(40), "null"),
        (
            "markup as the org",
            code(|l| l.org = "<img src=x>".into()),
            "null",
        ),
        (
            "a script as an address",
            code(|l| l.addresses = vec!["javascript:alert(1)".into()]),
            "null",
        ),
        (
            "a path in an address",
            code(|l| l.addresses = vec!["https://a.org/x?y".into()]),
            "null",
        ),
        ("no code", code(|l| l.code.clear()), "null"),
        (
            "a short server key",
            code(|l| l.server_key = vec![7; 31].into()),
            "null",
        ),
    ] {
        assert_eq!(page_reads(&hash), read, "{name}");
    }
}

/// The page itself, both scripts, with just enough of a browser: what ends up in which element.
fn page_shows(hash: &str, framed: bool) -> String {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../site/join");
    let run = "const [folder, hash, framed] = process.argv.slice(1);
        const elements = {};
        const element = (id) => (elements[id] ??= { hidden: true, addEventListener() {} });
        const window = { addEventListener() {} };
        window.self = window;
        window.top = framed === 'true' ? {} : window;
        const page = { window, location: { hash, href: '' }, document: { getElementById: element },
          atob, TextDecoder, Uint8Array };
        const vm = require('vm');
        vm.createContext(page);
        for (const file of ['invite.js', 'join.js'])
          vm.runInContext(require('fs').readFileSync(`${folder}/${file}`, 'utf8'), page);
        const { broken, invite, org, servers, open } = elements;
        process.stdout.write([broken?.hidden, invite?.hidden, org?.textContent, servers?.textContent, open?.href]
          .map(String).join('|'));";
    let framed = framed.to_string();
    let done = Command::new("node")
        .args(["-e", run, "--", folder, hash, &framed])
        .output()
        .expect("node is needed for this test");
    let problem = String::from_utf8_lossy(&done.stderr);
    assert!(done.status.success(), "{problem}");
    String::from_utf8_lossy(&done.stdout).into_owned()
}

#[test]
fn the_invite_page_shows_a_whole_invite_and_nothing_else() {
    let good = code(|l| l.addresses = vec!["https://a.example".into()]);
    let shown = format!("true|false|farm-2|https://a.example|oniontato://join/{good}");
    for (name, hash, framed, shows) in [
        ("an invite", format!("#{good}"), false, shown.as_str()),
        (
            "a broken one",
            "#nonsense".to_owned(),
            false,
            "false|true|undefined|undefined|undefined",
        ),
        (
            "in a frame",
            format!("#{good}"),
            true,
            "undefined|undefined|undefined|undefined|undefined",
        ),
    ] {
        assert_eq!(page_shows(&hash, framed), shows, "{name}");
    }
}
