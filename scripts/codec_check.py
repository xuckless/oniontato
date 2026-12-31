"""Refuses what holds a codec we may not give away.

    python3 scripts/codec_check.py <libraries or programs>
"""
import sys
from pathlib import Path

# What each leaves in a file: symbols in a library, messages and library names in a program without symbols.
CODECS = {
    "OpenH264, an H.264 encoder that patents cover": (b"WelsCreateSVCEncoder", b"[OpenH264]"),
    "FFmpeg, which is LGPL and decodes patented formats": (b"avcodec_", b"MPEG-4 AVC"),
    "H.264 through VAAPI video hardware": (b"Failed to open VAAPI display", b"Failed to initialize VAAPI"),
    "H.264 and H.265 through NVIDIA video hardware": (b"NVENC disabled", b"NVENC API entry points"),
}


def check(files):
    """Stops with the reason if any of `files` holds one of [`CODECS`]."""
    found = []
    for file in files:
        data = Path(file).read_bytes()
        found += [f"{Path(file).name} contains {name}." for name, marks in CODECS.items() if any(m in data for m in marks)]
    if found:
        raise SystemExit(
            "\n".join(found)
            + "\nNothing was packed: we don't publish these until the codec question is settled (docs/releasing.md)."
        )


if __name__ == "__main__":
    check(sys.argv[1:])
    print("No OpenH264, no FFmpeg, no code for H.264 or H.265 on video hardware.")
