//! `scripts/notices.py`, run on made-up crates: what goes into `THIRD-PARTY.txt`, and what stops a release.

#![cfg(unix)]

use std::{fs, path::Path, process::Command};

const RUN: &str = "import json, sys
sys.path.insert(0, sys.argv[1])
from pathlib import Path
from notices import closure, third_party
meta = json.loads(sys.argv[2])
print(third_party(closure(meta, {'ours'}), Path(sys.argv[3]), Path(sys.argv[4])))";

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
    fs::write(path, text).expect("written");
}

/// A crate: its name, its licence, and the files in its folder.
type Made = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);

/// The output, or why there is none, for our program built from `crates`; `libwebrtc` is what a download left.
fn packed(crates: &[Made], libwebrtc: &[&str]) -> Result<String, String> {
    let root = tempfile::tempdir().expect("a folder");
    let root = root.path();
    for name in ["Apache-2.0", "MPL-2.0", "MIT"] {
        write(
            &root.join(format!("licenses/{name}.txt")),
            &format!("standard {name}"),
        );
    }
    for (at, text) in libwebrtc.iter().enumerate() {
        let out = format!("release/build/scratch/{at}/out/livekit_webrtc/livekit/a/b");
        write(&root.join("target").join(out).join("LICENSE.md"), text);
    }
    let package = |name: &str, licence: &str, source: &str| {
        let manifest = root.join(name).join("Cargo.toml").display().to_string();
        format!(
            r#"{{"id":"{name}","name":"{name}","version":"1.0.0","license":"{licence}","source":{source},
            "authors":["A. Author"],"manifest_path":"{manifest}"}}"#
        )
    };
    let needs =
        |name: &str, kind: &str| format!(r#"{{"pkg":"{name}","dep_kinds":[{{"kind":{kind}}}]}}"#);
    let mut packages = vec![
        package("ours", "MPL-2.0", "null"),
        package("tool", "Secret", "\"registry\""),
    ];
    // Ours needs each of them, and a tool only to build with, which is not in the program.
    let mut ours = vec![needs("tool", "\"build\"")];
    let mut nodes = vec![r#"{"id":"tool","deps":[]}"#.to_owned()];
    for (name, licence, files) in crates {
        packages.push(package(name, licence, "\"registry\""));
        ours.push(needs(name, "null"));
        nodes.push(format!(r#"{{"id":"{name}","deps":[]}}"#));
        for (file, text) in *files {
            write(&root.join(name).join(file), text);
        }
    }
    nodes.push(format!(r#"{{"id":"ours","deps":[{}]}}"#, ours.join(",")));
    let meta = format!(
        r#"{{"packages":[{}],"resolve":{{"nodes":[{}]}}}}"#,
        packages.join(","),
        nodes.join(",")
    );
    let scripts = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts");
    let done = Command::new("python3")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .args(["-c", RUN, scripts, &meta])
        .args([root.join("licenses"), root.join("target")])
        .output()
        .expect("python3 is needed for this test");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    match done.status.success() {
        true => Ok(text(&done.stdout)),
        false => Err(text(&done.stderr)),
    }
}

#[test]
fn every_crate_brings_its_text_or_a_standard_one() {
    let cases: [(&str, &[Made], &[&str]); 7] = [
        (
            "its own, the same one once for both",
            &[
                ("one", "MIT", &[("LICENSE", "shared words")]),
                ("two", "MIT", &[("LICENSE-MIT", "shared words\n")]),
            ],
            &["one 1.0.0, two 1.0.0", "shared words"],
        ),
        (
            "none, and a choice",
            &[("bare", "MIT OR Apache-2.0", &[])],
            &["standard Apache-2.0", "By A. Author"],
        ),
        (
            "none, and MIT alone",
            &[("bare", "MIT", &[])],
            &["standard MIT"],
        ),
        (
            "none, and both needed",
            &[("bare", "(MIT OR Zlib) AND MPL-2.0", &[])],
            &["standard MIT", "standard MPL-2.0"],
        ),
        (
            "a notice is passed on and is not the licence",
            &[("noted", "Apache-2.0", &[("NOTICE.md", "please say")])],
            &["please say", "standard Apache-2.0"],
        ),
        (
            "code deeper down has its own, and the crate still needs one",
            &[("deep", "MIT", &[("vendor/COPYING", "the vendor's")])],
            &["the vendor's", "standard MIT"],
        ),
        (
            "what only looks like a text",
            &[(
                "odd",
                "MIT",
                &[("license.yml", "a workflow"), ("LICENSE.spdx", "a tag")],
            )],
            &["standard MIT"],
        ),
    ];
    for (name, crates, holds) in cases {
        let said = packed(crates, &[]).expect(name);
        for part in holds {
            assert!(said.contains(part), "{name}: {part:?} in {said}");
        }
        for absent in ["a workflow", "a tag", "tool 1.0.0", "ours 1.0.0"] {
            assert!(!said.contains(absent), "{name}: {absent:?} in {said}");
        }
    }
}

#[test]
fn a_missing_text_stops_the_release() {
    const WEBRTC: &[Made] = &[("webrtc-sys", "Apache-2.0", &[])];
    for (name, crates, libwebrtc, says) in [
        (
            "a licence we have no text for",
            &[("odd", "Zlib", &[][..])][..],
            &[][..],
            "odd 1.0.0 ships no licence text",
        ),
        ("no libwebrtc notices", WEBRTC, &[], "found 0"),
        ("two that differ", WEBRTC, &["one", "other"], "found 2"),
    ] {
        let problem = packed(crates, libwebrtc).expect_err(name);
        assert!(problem.contains(says), "{name}: {problem}");
    }
    let said = packed(WEBRTC, &["all of its parts", "all of its parts"]).expect("one text");
    assert!(
        said.contains("libwebrtc and what is built into it"),
        "{said}"
    );
    assert!(said.contains("all of its parts"), "{said}");
}
