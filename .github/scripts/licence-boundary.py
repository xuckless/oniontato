#!/usr/bin/env python3
"""Only the server and the relay may link the AGPL crates (docs/build-brief.md, rule 9).

cargo-deny's `wrappers` can't tell a test dependency from a shipped one, so this checks the shipped kinds.
"""
import json
import subprocess
import sys

AGPL = {"oniontato-server", "oniontato-relay"}

meta = json.loads(
    subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--no-deps", "--locked"])
)
bad = [
    f"{package['name']} -> {dep['name']} ({dep['kind'] or 'normal'})"
    for package in meta["packages"]
    if package["name"] not in AGPL
    for dep in package["dependencies"]
    if dep["name"] in AGPL and dep["kind"] != "dev"
]
if bad:
    sys.exit("Only the server and relay may depend on AGPL crates:\n  " + "\n  ".join(bad))
print("licence boundary ok")
