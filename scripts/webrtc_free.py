"""Makes LiveKit's scripts for libwebrtc build it without OpenH264, FFmpeg and H.265, from one commit of WebRTC.

    python3 scripts/webrtc_free.py <webrtc-sys/libwebrtc of github.com/livekit/rust-sdks>

The workflow .github/workflows/webrtc.yml does this to a checkout of LiveKit's repository at the commit it names.
"""
import sys
from pathlib import Path

# github.com/webrtc-sdk/webrtc, the commit in the name of LiveKit's tag webrtc-a6e4448, which webrtc-sys 0.4.2 uses.
WEBRTC = "a6e44487fb2a1bf9d6e741fe25cb21d21d478215"

# For each script, what stands there and what takes its place. Each must be there exactly once.
EDITS = {
    ".gclient": [("webrtc.git@m150_release", f"webrtc.git@{WEBRTC}")],
    "build_linux.sh": [
        ('  ffmpeg_branding=\\"Chrome\\" \\\n', ""),
        ("rtc_use_h264=true", "rtc_use_h264=false"),
        ("rtc_use_h265=true", "rtc_use_h265=false"),
    ],
    "build_macos.sh": [("rtc_use_h264=true", "rtc_use_h264=false"), ("rtc_use_h265=true", "rtc_use_h265=false")],
    "build_windows.cmd": [('rtc_use_h264=true ffmpeg_branding=\\"Chrome\\"', "rtc_use_h264=false rtc_use_h265=false")],
}


def edit(folder):
    for name, changes in EDITS.items():
        script = Path(folder) / name
        text = script.read_text(encoding="utf-8")
        for old, new in changes:
            if text.count(old) != 1:
                raise SystemExit(f"{name}: expected {old!r} once. LiveKit's script is not the one this was written for.")
            text = text.replace(old, new)
        script.write_text(text, encoding="utf-8")


if __name__ == "__main__":
    edit(sys.argv[1])
