#!/usr/bin/env python3
"""Makes the release archives for the system this runs on, and their list of sums, in dist/.

    python3 scripts/package.py

macOS needs `cargo parallax` 0.12, which makes the .app bundles. Nothing is signed or uploaded.
"""
import datetime
import json
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import zipfile
from pathlib import Path

# No __pycache__ is left in the repository.
sys.dont_write_bytecode = True
from codec_check import check
from notices import closure, third_party

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist"
SYSTEM = {"Linux": "linux", "Darwin": "macos", "Windows": "windows"}[platform.system()]
ARCH = {"x86_64": "x86_64", "amd64": "x86_64", "arm64": "aarch64", "aarch64": "aarch64"}[platform.machine().lower()]
EXE = ".exe" if SYSTEM == "windows" else ""

# What each archive holds. A program built from another crate, or another licence, is a row here.
ARCHIVES = {
    "app": {
        "apps": [("client", "oniontato", "Oniontato")],
        "programs": [],
        "licences": ["apps/client/LICENSE"],
    },
    "server": {
        "apps": [("dashboard", "oniontato-dashboard", "Oniontato Server")],
        # The dashboard runs the server it finds beside itself.
        "programs": ["oniontato-server"],
        "licences": ["apps/dashboard/LICENSE", "crates/server/LICENSE"],
    },
}
ICONS = {"linux": ("oniontato-icon.svg", "icon.svg"), "windows": ("oniontato.ico", "oniontato.ico")}
# Put beside the programs of every archive: it checks the next update.
CHECKER = "oniontato-release"
# A release compiles none of webrtc-sys's code for H.264 and H.265 on video hardware, whatever this computer has: it
# looks for each where these say.
NO_HARDWARE_CODECS = {"CUDA_HOME": "no-cuda-in-a-release", "LK_JETSON_MMAPI_DIR": "no-jetson-in-a-release"}
if SYSTEM == "linux":
    NO_HARDWARE_CODECS["PKG_CONFIG"] = str(ROOT / "scripts" / "pkg-config-without-libva")


def run(*command, cwd=ROOT):
    subprocess.run([str(part) for part in command], cwd=cwd, check=True, env={**os.environ, **NO_HARDWARE_CODECS})


def build():
    """Builds everything, and returns cargo's target folder, the version and what cargo knows of this system's build."""
    said = subprocess.check_output(["rustc", "-vV"], cwd=ROOT, encoding="utf-8")
    host = next(line.split()[1] for line in said.splitlines() if line.startswith("host:"))
    meta = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", host], cwd=ROOT
        )
    )
    target = Path(meta["target_directory"])
    version = next(p["version"] for p in meta["packages"] if p["name"] == "oniontato")
    packages = [CHECKER] + [name for row in ARCHIVES.values() for name in row["programs"]]
    if SYSTEM != "macos":
        packages += [package for row in ARCHIVES.values() for _, package, _ in row["apps"]]
    run("cargo", "build", "--release", "--locked", *[arg for name in packages for arg in ("-p", name)])
    if SYSTEM == "macos":
        for row in ARCHIVES.values():
            for folder, _, _ in row["apps"]:
                run("cargo", "parallax", "build", "macos", "--release", cwd=ROOT / "apps" / folder)
    return target, version, meta


def stage(name, row, target, version, meta):
    """Lays the files of one archive out in a folder."""
    into = target / "package" / name
    shutil.rmtree(into, ignore_errors=True)
    into.mkdir(parents=True)
    release = target / "release"
    programs = []
    for _, package, title in row["apps"]:
        if SYSTEM == "macos":
            bundle = into / f"{title}.app"
            shutil.copytree(target / "parallax" / "macos" / package / f"{title}.app", bundle, symlinks=True)
            for program in row["programs"]:
                shutil.copy2(release / program, bundle / "Contents" / "MacOS" / program)
            # Adding a program breaks the bundle's signature. This one says nothing about who made it.
            run("codesign", "--force", "--deep", "--sign", "-", bundle)
            programs += (bundle / "Contents" / "MacOS").iterdir()
        else:
            for program in [package, *row["programs"]]:
                programs.append(shutil.copy2(release / f"{program}{EXE}", into / f"{program}{EXE}"))
    programs.append(shutil.copy2(release / f"{CHECKER}{EXE}", into / f"{CHECKER}{EXE}"))
    check(programs)
    if SYSTEM in ICONS:
        source, as_name = ICONS[SYSTEM]
        shutil.copy2(ROOT / "assets" / "brand" / source, into / as_name)
    licences = [(ROOT / path).read_text(encoding="utf-8") for path in row["licences"]]
    (into / "LICENSE").write_text("\n\n".join(licences), encoding="utf-8")
    roots = {CHECKER, *row["programs"], *(package for _, package, _ in row["apps"])}
    notices = third_party(closure(meta, roots), ROOT / "licenses", target)
    (into / "THIRD-PARTY.txt").write_text(notices, encoding="utf-8")
    (into / "SOURCE.txt").write_text(
        f"Built from https://github.com/xuckless/oniontato, tag v{version}. The source of every part is there.\n",
        encoding="utf-8",
    )
    return into


def neutral(entry):
    """Nothing about who built it goes into an archive."""
    entry.uid = entry.gid = 0
    entry.uname = entry.gname = ""
    return entry


def pack(folder, stem):
    if SYSTEM == "windows":
        path = DIST / f"{stem}.zip"
        with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
            for file in sorted(folder.rglob("*")):
                archive.write(file, file.relative_to(folder).as_posix())
    else:
        path = DIST / f"{stem}.tar.gz"
        with tarfile.open(path, "w:gz") as archive:
            for child in sorted(folder.iterdir()):
                archive.add(child, child.name, filter=neutral)
    return path


def main():
    target, version, meta = build()
    shutil.rmtree(DIST, ignore_errors=True)
    DIST.mkdir()
    made = [
        pack(stage(name, row, target, version, meta), f"oniontato-{name}-{version}-{SYSTEM}-{ARCH}")
        for name, row in ARCHIVES.items()
    ]
    for script in ("install.sh", "install.ps1"):
        made.append(Path(shutil.copy2(ROOT / "scripts" / script, DIST / script)))
    today = datetime.date.today().isoformat()
    sums = subprocess.check_output([str(target / "release" / f"{CHECKER}{EXE}"), "list", version, today, *map(str, made)])
    (DIST / "SHA256SUMS").write_bytes(sums)
    print(sums.decode(), end="")
    print(f"In {DIST}. Not signed: scripts/sign-release.sh does that.")


if __name__ == "__main__":
    main()
