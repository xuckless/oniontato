"""Tests of what stands between a codec we may not give away and a release. No real library is needed.

    python3 -B -m unittest discover -s scripts
"""
import hashlib
import json
import os
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

import package
from codec_check import check
from notices import webrtc_notices
from webrtc_free import EDITS, edit
from webrtc_fetch import PINS, fetch


class Release(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)

    def file(self, name, data):
        path = self.folder / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def test_a_forbidden_codec_is_named(self):
        for data, name in [
            (b"\0WelsCreateSVCEncoder\0", "OpenH264"),
            (b"\0[OpenH264] this = \0", "OpenH264"),
            (b"\0avcodec_send_packet\0", "FFmpeg"),
            (b"\0H.264 / AVC / MPEG-4 AVC\0", "FFmpeg"),
            (b"\0Failed to open VAAPI display.\0", "VAAPI"),
            (b"\0CUDA is not available, NVENC disabled.\0", "NVIDIA"),
        ]:
            with self.subTest(data=data), self.assertRaisesRegex(SystemExit, f"contains {name}|through {name}"):
                check([self.file("program", data)])
        # What a build without the hardware's codecs says of them is not them.
        check([self.file("program", b"VAAPI support is not compiled in. NVENC support is not compiled in. h264")])

    @unittest.skipIf(package.SYSTEM == "macos", "a Mac's programs come out of cargo parallax's bundles")
    def test_nothing_is_packed_with_a_forbidden_codec(self):
        for program in ("oniontato", "oniontato-release"):
            self.file(f"release/{program}{package.EXE}", b"[OpenH264]" if program == "oniontato" else b"clean")
        with self.assertRaisesRegex(SystemExit, "oniontato.*OpenH264(.|\n)*Nothing was packed"):
            package.stage("app", package.ARCHIVES["app"], self.folder, "0.0.0", None)
        self.assertFalse((self.folder / "package" / "app" / "THIRD-PARTY.txt").exists())

    def test_the_notices_are_those_of_the_library_that_was_used(self):
        downloaded = "release/build/scratch/x/out/livekit_webrtc/livekit/y/z/LICENSE.md"
        self.file(downloaded, b"downloaded")
        custom = self.file("custom/LICENSE.md", b"our own").parent
        with mock.patch.dict(os.environ, {"LK_CUSTOM_WEBRTC": str(custom)}):
            self.assertEqual(webrtc_notices(self.folder), "our own")
        # Never the download's when the library it came from was not linked.
        with mock.patch.dict(os.environ, {"LK_CUSTOM_WEBRTC": str(self.folder / "bare")}):
            self.assertRaisesRegex(SystemExit, "is not there", webrtc_notices, self.folder)
        with mock.patch.dict(os.environ, {"LK_CUSTOM_WEBRTC": ""}):
            self.assertEqual(webrtc_notices(self.folder), "downloaded")

    def test_only_the_pinned_library_is_unpacked(self):
        archive = self.folder / "webrtc.zip"
        with zipfile.ZipFile(archive, "w") as contents:
            contents.writestr("linux-x64-release/LICENSE.md", "its notices")
        sha256 = hashlib.sha256(archive.read_bytes()).hexdigest()
        into = self.folder / "into"
        for pins, reason in [
            ({}, "No library is pinned"),
            ({"linux-x64-release": {"sha256": "0" * 64}}, "not the pinned library"),
        ]:
            with self.subTest(reason), self.assertRaisesRegex(SystemExit, reason):
                fetch("linux-x64-release", pins, into, archive)
        self.assertEqual(list(into.iterdir()), [])
        unpacked = fetch("linux-x64-release", {"linux-x64-release": {"sha256": sha256}}, into, archive)
        self.assertEqual((unpacked / "LICENSE.md").read_text(encoding="utf-8"), "its notices")
        # The pins in the repository are read the same way.
        self.assertIsInstance(json.loads(PINS.read_text(encoding="utf-8")), dict)

    def test_livekits_scripts_are_changed_or_nothing_is(self):
        for name, changes in EDITS.items():
            self.file(name, "".join(old for old, _ in changes).encode())
        edit(self.folder)
        for name, changes in EDITS.items():
            self.assertEqual((self.folder / name).read_text(encoding="utf-8"), "".join(new for _, new in changes))
        # A second time there is nothing left to change: that is a script this was not written for.
        self.assertRaisesRegex(SystemExit, "not the one", edit, self.folder)


if __name__ == "__main__":
    unittest.main()
