"""THIRD-PARTY.txt: the licence texts of everything built into an archive that is not ours.

The texts come from each crate's own source folder, so no tool has to be installed. A crate that ships none gets the
standard text of its licence from licenses/, and a licence with no text there stops the build.
"""
import os
import re
from pathlib import Path

# A licence's own text, or a notice it asks to be passed on.
TEXT = re.compile(r"^(licen[cs]e|copying|unlicense|notice)", re.I)
NOT_TEXT = {".rs", ".py", ".toml", ".json", ".c", ".h", ".yml", ".yaml", ".spdx"}
# Texts kept under other names: crate to files.
ELSEWHERE = {"freetype-sys": ["freetype2/docs/FTL.TXT"]}
# libwebrtc is downloaded built, with the notices of all that is in it, under cargo's output folder.
WEBRTC = "out/livekit_webrtc/livekit/*/*/LICENSE.md"


def closure(meta, roots):
    """The packages built into the programs `roots`: what they depend on normally, however deep."""
    packages = {p["id"]: p for p in meta["packages"]}
    needs = {
        node["id"]: [d["pkg"] for d in node["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
        for node in meta["resolve"]["nodes"]
    }
    seen, todo = set(), [p["id"] for p in meta["packages"] if p["source"] is None and p["name"] in roots]
    while todo:
        package = todo.pop()
        if package not in seen:
            seen.add(package)
            todo += needs[package]
    return [packages[package] for package in seen]


def standard(expression, licenses):
    """The standard texts that satisfy an SPDX expression: one of each `OR`, all of each `AND`. None: not all here."""
    texts = []
    for part in re.split(r"\bAND\b", expression or ""):
        choices = [name.strip(" ()") for name in re.split(r"\bOR\b|/", part)]
        # In this order where there is a choice.
        usable = [name for name in ("Apache-2.0", "MPL-2.0", "MIT") if name in choices]
        if not usable:
            return None
        texts.append((licenses / f"{usable[0]}.txt").read_text(encoding="utf-8"))
    return texts


def texts_of(package, licenses):
    root = Path(package["manifest_path"]).parent
    found = sorted(
        file for file in root.rglob("*") if TEXT.match(file.name) and file.suffix not in NOT_TEXT and file.is_file()
    )
    found += [root / name for name in ELSEWHERE.get(package["name"], [])]
    texts = [file.read_text(encoding="utf-8", errors="replace") for file in found]
    # A notice alone is not the licence, and neither is the licence of some code deeper down.
    if not any(file.parent == root and not file.name.lower().startswith("notice") for file in found):
        fallback = standard(package["license"], licenses)
        if fallback is None:
            raise SystemExit(
                f"{package['name']} {package['version']} ships no licence text, and licenses/ has none for "
                f"{package['license']!r}. Nothing was packed."
            )
        authors = ", ".join(package["authors"]) or "its authors"
        texts += [f"The standard text; this crate ships none. By {authors}.\n\n{text}" for text in fallback]
    return texts


def webrtc_notices(target):
    """libwebrtc's own notices, from the library this build linked: LK_CUSTOM_WEBRTC's, or else the one download."""
    custom = os.environ.get("LK_CUSTOM_WEBRTC")
    if custom:
        notices = Path(custom) / "LICENSE.md"
        if not notices.is_file():
            raise SystemExit(f"LK_CUSTOM_WEBRTC is set, and {notices} is not there. Nothing was packed.")
        return notices.read_text(encoding="utf-8", errors="replace")
    found = {
        file.read_text(encoding="utf-8", errors="replace")
        for pattern in (f"release/build/scratch/*/{WEBRTC}", f"*/release/build/scratch/*/{WEBRTC}")
        for file in target.glob(pattern)
    }
    if len(found) != 1:
        raise SystemExit(
            f"expected the notices of one libwebrtc under {target}, found {len(found)}. Run `cargo clean` and try "
            "again. Nothing was packed."
        )
    return found.pop()


def third_party(packages, licenses, target):
    """The whole file for an archive that holds `packages`; each text once, with all it is for."""
    by_text = {}
    theirs = sorted((p for p in packages if p["source"] is not None), key=lambda p: (p["name"], p["version"]))
    entries = [(f"{p['name']} {p['version']}", texts_of(p, licenses)) for p in theirs]
    entries.append(("the Rust standard library", standard("MIT OR Apache-2.0", licenses)))
    if any(p["name"] == "webrtc-sys" for p in theirs):
        entries.append(("libwebrtc and what is built into it", [webrtc_notices(target)]))
    for name, texts in entries:
        for text in texts:
            names = by_text.setdefault(text.replace("\r\n", "\n").strip(), [])
            if name not in names:
                names.append(name)
    head = (
        "What this program is built from that is not Oniontato's own, and the licence texts that come with it.\n"
        "The source of a crate named here is at https://crates.io/crates/<name>/<version>.\n"
    )
    blocks = [f"{'=' * 100}\n{', '.join(names)}\n{'=' * 100}\n\n{text}\n" for text, names in by_text.items()]
    return "\n".join([head, *blocks])
