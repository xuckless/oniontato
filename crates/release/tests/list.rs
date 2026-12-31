use std::fs;

use oniontato_protocol::sign::{Keys, SEED};
use oniontato_release::{List, Version, keygen, open_key, sign, verify};

const SUM: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

#[test]
fn versions_are_three_numbers_compared_as_numbers() {
    for (text, read) in [
        ("0.2.0", Some([0, 2, 0])),
        ("10.0.12", Some([10, 0, 12])),
        ("1.2", None),
        ("1.2.3.4", None),
        ("1.2.x", None),
        ("1..3", None),
        ("-1.2.3", None),
        ("+1.2.3", None),
        ("1.2.3-rc1", None),
        ("1.2.1234567890", None),
        ("", None),
    ] {
        assert_eq!(Version::parse(text), read.map(Version), "{text:?}");
    }
    assert!(Version::parse("0.9.0") < Version::parse("0.10.0"));
}

#[test]
fn a_list_names_plain_files_once() {
    let head = "oniontato 1.2.3 2026-12-31\n";
    let line = |name: &str| format!("{SUM}  {name}\n");
    for (name, text, good) in [
        (
            "as made",
            format!("{head}{}{}", line("a.tar.gz"), line("install.sh")),
            true,
        ),
        ("no files", head.to_owned(), false),
        ("no date", format!("oniontato 1.2.3\n{}", line("a")), false),
        (
            "odd date",
            format!("oniontato 1.2.3 today\n{}", line("a")),
            false,
        ),
        (
            "odd version",
            format!("oniontato 1.2 2026-12-31\n{}", line("a")),
            false,
        ),
        (
            "another program",
            format!("other 1.2.3 2026-12-31\n{}", line("a")),
            false,
        ),
        ("a slash", format!("{head}{}", line("bin/a")), false),
        ("a backslash", format!("{head}{}", line("bin\\a")), false),
        ("upward", format!("{head}{}", line("..")), false),
        ("two dots inside", format!("{head}{}", line("a..b")), false),
        ("the folder", format!("{head}{}", line(".")), false),
        ("a space", format!("{head}{}", line("a b")), false),
        ("twice", format!("{head}{}{}", line("a"), line("a")), false),
        ("short sum", format!("{head}abc  a\n"), false),
    ] {
        assert_eq!(List::parse(&text).is_ok(), good, "{name}");
        if let Ok(list) = List::parse(&text) {
            assert_eq!(list.to_string(), text, "{name}");
        }
    }
}

#[test]
fn only_both_halves_over_these_bytes_are_accepted() {
    let keys = |byte| Keys::from_seed(&[byte; SEED]).expect("a seed");
    let (ours, theirs) = (keys(1), keys(2));
    let list = format!("oniontato 1.2.3 2026-12-31\n{SUM}  a\n").into_bytes();
    let good = sign(&ours, &list).expect("signed");
    let changed = String::from_utf8_lossy(&list)
        .replace("1.2.3", "1.2.4")
        .into_bytes();
    let flip = |at: usize| {
        let mut bad = good.clone();
        bad[at] ^= 1;
        bad
    };
    for (name, public, bytes, signature, accepted) in [
        ("as signed", ours.public(), &list, good.clone(), true),
        ("changed list", ours.public(), &changed, good.clone(), false),
        ("another key", theirs.public(), &list, good.clone(), false),
        (
            "classical half damaged",
            ours.public(),
            &list,
            flip(0),
            false,
        ),
        (
            "post-quantum half damaged",
            ours.public(),
            &list,
            flip(good.len() - 1),
            false,
        ),
        ("cut", ours.public(), &list, good[..64].to_vec(), false),
    ] {
        assert_eq!(
            verify(public, bytes, &signature).is_ok(),
            accepted,
            "{name}"
        );
    }
}

#[test]
fn a_key_file_opens_only_with_its_passphrase() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("release.hybrid");
    assert!(keygen(&path, b"").is_err(), "an empty passphrase");
    assert!(!path.exists());
    let public = keygen(&path, b"a long one").expect("a key");
    let made = fs::read(&path).expect("the file");
    assert!(keygen(&path, b"another").is_err(), "never written over");
    assert_eq!(fs::read(&path).expect("the file"), made);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::metadata(&path).expect("the file").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let opened = open_key(&path, b"a long one").expect("opened");
    assert_eq!(opened.public(), public);
    let other = folder.path().join("other");
    let changed = |at: usize| {
        let mut bytes = made.clone();
        bytes[at] ^= 1;
        bytes
    };
    for (name, bytes, passphrase, says) in [
        ("wrong passphrase", made.clone(), "a long on", "passphrase"),
        (
            "another version",
            changed(22),
            "a long one",
            "not a release key",
        ),
        (
            "changed inside",
            changed(made.len() - 1),
            "a long one",
            "passphrase",
        ),
        (
            "cut",
            made[..made.len() - 1].to_vec(),
            "a long one",
            "not a release key",
        ),
        (
            "far too big",
            vec![0; 1 << 20],
            "a long one",
            "not a release key",
        ),
    ] {
        fs::write(&other, bytes).expect("written");
        let problem = open_key(&other, passphrase.as_bytes())
            .err()
            .unwrap_or_default();
        assert!(problem.contains(says), "{name}: {problem:?}");
    }
}
