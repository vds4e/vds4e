#!/usr/bin/env python3
"""Copies the adapter and device-package sources into the sibling mirror repositories.

usage: tools/sync_mirrors.py [--check]

The vds4e/adapters and vds4e/devices repositories mirror `adapters/` and
`device-models/examples/`. They are expected next to this checkout. `--check`
reports differences, and catalog entries that disagree with the manifests,
without writing. Each mirror's top-level README and LICENSE are its own.
"""

import json
import os
import pathlib
import re
import subprocess
import sys

import yaml

ROOT = pathlib.Path(__file__).resolve().parents[1]
BLOB = "https://github.com/vds4e/vds4e/blob/main/"
MIRRORS = {"adapters": "adapters", "device-models/examples": "devices"}
OWN_FILES = {"README.md", "LICENSE", ".gitignore"}
LINK = re.compile(r"\]\((?!https?:|mailto:|#|/)([^)\s]+)\)")


def tracked(repository: pathlib.Path, path: str = ".") -> set[str]:
    output = subprocess.run(
        ["git", "-C", repository, "ls-files", "-z", "--cached", "--others",
         "--exclude-standard", "--", path],
        check=True, capture_output=True, text=True,
    ).stdout
    return {name for name in output.split("\0") if name and (repository / name).is_file()}


def mirrored(name: str, source_root: str) -> bytes:
    """File content with links that leave the mirrored tree made absolute."""
    data = (ROOT / name).read_bytes()
    if not name.endswith(".md"):
        return data

    def absolute(match: re.Match[str]) -> str:
        target, _, anchor = match[1].partition("#")
        resolved = os.path.normpath(os.path.join(os.path.dirname(name), target))
        if resolved.startswith(source_root + "/"):
            return match[0]
        return f"]({BLOB}{resolved}{'#' + anchor if anchor else ''})"

    return LINK.sub(absolute, data.decode()).encode()


def sync(source_root: str, mirror: pathlib.Path, check: bool) -> list[str]:
    wanted = {
        name[len(source_root) + 1:]: mirrored(name, source_root)
        for name in tracked(ROOT, source_root)
    }
    wanted = {name: data for name, data in wanted.items() if name not in OWN_FILES}
    changed = [
        name for name, data in sorted(wanted.items())
        if not (mirror / name).is_file() or (mirror / name).read_bytes() != data
    ]
    stale = sorted(tracked(mirror) - set(wanted) - OWN_FILES)
    if not check:
        for name in changed:
            target = mirror / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(wanted[name])
            target.chmod((ROOT / source_root / name).stat().st_mode & 0o777)
        for name in stale:
            (mirror / name).unlink()
    return [f"{mirror.name}: {name}" for name in changed] + [
        f"{mirror.name}: {name} (not in core)" for name in stale
    ]


def catalog_errors(registry: pathlib.Path) -> list[str]:
    catalog = json.loads((registry / "catalog.json").read_text())
    entries = catalog if isinstance(catalog, list) else catalog["packages"]
    listed = {(entry["id"], str(entry["version"]), entry["bus"]) for entry in entries}
    manifests = set()
    for path in (ROOT / "device-models/examples").glob("*/device-package.yaml"):
        manifest = yaml.safe_load(path.read_text())
        metadata = manifest["metadata"]
        manifests.add((metadata["id"], str(metadata["version"]), manifest["spec"]["bus"]["type"]))
    return [f"registry: catalog.json and the manifests disagree on {item}"
            for item in sorted(listed ^ manifests)]


def main() -> int:
    check = sys.argv[1:] == ["--check"]
    if sys.argv[1:] and not check:
        print(__doc__, file=sys.stderr)
        return 2
    differences = []
    for source_root, name in MIRRORS.items():
        mirror = ROOT.parent / name
        if (mirror / ".git").exists():
            differences += sync(source_root, mirror, check)
        else:
            print(f"skipped: {mirror} is not checked out")
    errors = []
    registry = ROOT.parent / "registry"
    if (registry / "catalog.json").is_file():
        errors = catalog_errors(registry)
    for line in differences + errors:
        print(line)
    return 1 if errors or (check and differences) else 0


if __name__ == "__main__":
    sys.exit(main())
