"""Fetches the libwebrtc that scripts/webrtc-pins.json names for this system, and unpacks it if its SHA-256 is right.

    python3 scripts/webrtc_fetch.py [the zip, if it is here already]

Prints what LK_CUSTOM_WEBRTC must be. Only this makes a build use it: `cargo build` without the variable downloads
LiveKit's library, as before.
"""
import hashlib
import json
import platform
import shutil
import sys
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PINS = ROOT / "scripts" / "webrtc-pins.json"


def this_system():
    system = {"Linux": "linux", "Darwin": "mac", "Windows": "win"}[platform.system()]
    arch = {"x86_64": "x64", "amd64": "x64", "arm64": "arm64", "aarch64": "arm64"}[platform.machine().lower()]
    return f"{system}-{arch}-release"


def fetch(name, pins, into, archive=None):
    """The folder of the library `name` under `into`. Nothing is unpacked unless the zip is the pinned one."""
    pin = pins.get(name)
    if pin is None:
        raise SystemExit(f"No library is pinned for {name} in scripts/webrtc-pins.json yet.")
    into.mkdir(parents=True, exist_ok=True)
    if archive is None:
        if not pin.get("url", "").startswith("https://"):
            raise SystemExit(f"{name} has no https address to fetch it from. Give the zip's path instead.")
        archive = into / f"webrtc-{name}.zip"
        urllib.request.urlretrieve(pin["url"], archive)
    # Not `hashlib.file_digest`: the Python of the release's Linux runner is too old for it.
    sha256 = hashlib.sha256(Path(archive).read_bytes()).hexdigest()
    if sha256 != pin["sha256"]:
        raise SystemExit(f"{archive} is not the pinned library: its SHA-256 is {sha256}. It was not unpacked.")
    unpacked = into / sha256
    shutil.rmtree(unpacked, ignore_errors=True)
    with zipfile.ZipFile(archive) as contents:
        contents.extractall(unpacked)
    return unpacked / name


def main():
    archive = Path(sys.argv[1]) if len(sys.argv) > 1 else None
    pins = json.loads(PINS.read_text(encoding="utf-8"))
    print(f"LK_CUSTOM_WEBRTC={fetch(this_system(), pins, ROOT / 'target' / 'webrtc', archive)}")


if __name__ == "__main__":
    main()
