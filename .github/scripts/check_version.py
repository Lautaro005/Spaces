#!/usr/bin/env python3
"""Checks that the version is the same everywhere and that CHANGELOG.md has its entry. Prints it."""
import json
import re
import sys
from pathlib import Path

root = Path(__file__).resolve().parents[2]
cargo = re.search(r'^version = "([^"]+)"', (root / "Cargo.toml").read_text(), re.M).group(1)
tauri = json.loads((root / "apps/desktop/src-tauri/tauri.conf.json").read_text())["version"]
pkg = json.loads((root / "apps/desktop/package.json").read_text())["version"]
lock = json.loads((root / "apps/desktop/package-lock.json").read_text())["version"]
versions = {"Cargo.toml": cargo, "tauri.conf.json": tauri, "package.json": pkg, "package-lock.json": lock}
if len(set(versions.values())) != 1:
    sys.exit(f"the versions differ: {versions}")
if not re.search(rf"^## \[{re.escape(cargo)}\]", (root / "CHANGELOG.md").read_text(), re.M):
    sys.exit(f"CHANGELOG.md has no '## [{cargo}]' entry")
print(cargo)
