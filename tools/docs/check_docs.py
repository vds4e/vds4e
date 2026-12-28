#!/usr/bin/env python3
"""Check the repository's Markdown documentation.

Scans tracked and untracked-but-not-ignored ``*.md`` files and reports:

* relative links and images whose target does not exist;
* heading anchors that match no GitHub heading slug or HTML id;
* code fences that are never closed;
* active uses of the former repository URL;
* device packages and adapters that have no README.md.

Links and headings inside code fences, inline code and HTML comments are
ignored. The former repository URL is also searched inside code fences,
because clone and download commands live there.

Exit status: 0 no findings, 1 findings, 2 the check could not run.
"""

from __future__ import annotations

import argparse
import os
import re
import subprocess
import sys
import unicodedata
from pathlib import Path
from typing import NamedTuple
from urllib.parse import unquote

FORMER_REPOSITORY = "haknkayaa/virtualdevicesimulatorforembedded"
# Historical records keep the names that were valid when they were written.
HISTORY_DIRECTORIES = {"history"}
HISTORY_FILES = {"CHANGELOG.md"}
# Templates hold placeholder links.
PLACEHOLDER = "{{"
SKIP_DIRECTORIES = {".git", "node_modules", "target", "build", "dist"}

FENCE = re.compile(r"^ {0,3}(`{3,}|~{3,})(.*)$")
INLINE_CODE = re.compile(r"(`+)(?!`).*?(?<!`)\1(?!`)", re.DOTALL)
COMMENT = re.compile(r"<!--.*?-->", re.DOTALL)
INLINE_TARGET = re.compile(r"\]\(\s*(<[^<>\n]*>|(?:[^()\s]|\((?:[^()\s]|\([^()\s]*\))*\))*)")
REFERENCE_DEFINITION = re.compile(r"^ {0,3}\[(?!\^)[^\]]+\]:\s*(<[^<>]*>|\S+)")
HTML_TARGET = re.compile(r"<(?:a|img|source)\b[^>]*?\s(href|src|srcset)\s*=\s*([\"'])(.*?)\2", re.I)
HTML_ID = re.compile(r"<[a-z][^>]*?\s(?:id|name)\s*=\s*([\"'])(.*?)\1", re.I)
ATX_HEADING = re.compile(r"^ {0,3}#{1,6}(?:\s+(.*?))?(?:\s+#+)?\s*$")
SETEXT_UNDERLINE = re.compile(r"^ {0,3}(=+|-+)\s*$")
SCHEME = re.compile(r"^[a-z][a-z0-9+.-]*:", re.I)


class Finding(NamedTuple):
    path: str
    line: int
    message: str

    def __str__(self) -> str:
        return f"{self.path}:{self.line}: {self.message}"


def repository_files(root: Path) -> list[str]:
    """Return tracked and untracked-not-ignored files as POSIX paths."""
    if (root / ".git").exists():
        output = subprocess.run(
            ["git", "-C", str(root), "ls-files", "-z", "--cached", "--others",
             "--exclude-standard"],
            check=True,
            capture_output=True,
        ).stdout
        names = output.decode("utf-8", "surrogateescape").split("\0")
        return sorted({name for name in names if name and (root / name).exists()})
    found = []
    for directory, subdirectories, names in os.walk(root):
        subdirectories[:] = [name for name in subdirectories if name not in SKIP_DIRECTORIES]
        base = Path(directory).relative_to(root)
        found.extend((base / name).as_posix() for name in names)
    return sorted(found)


def mask_fences(text: str) -> tuple[list[str], int | None]:
    """Blank fenced code blocks; also return the line of an unclosed fence."""
    lines = []
    fence = ""
    opened = 0
    for number, line in enumerate(text.splitlines(), 1):
        match = FENCE.match(line)
        if fence:
            if (match and match[1][0] == fence[0] and len(match[1]) >= len(fence)
                    and not match[2].strip()):
                fence = ""
            lines.append("")
        elif match and not (match[1][0] == "`" and "`" in match[2]):
            fence, opened = match[1], number
            lines.append("")
        else:
            lines.append(line)
    return lines, opened if fence else None


def blank(match: re.Match[str]) -> str:
    """Replace a match by spaces while keeping line numbers."""
    return re.sub(r"[^\n]", " ", match[0])


def heading_text(source: str) -> str:
    """Reduce heading Markdown to the text GitHub builds the slug from."""
    codes: list[str] = []

    def keep(match: re.Match[str]) -> str:
        codes.append(match[0].strip("`").strip())
        return f"\x00{len(codes) - 1}\x00"

    text = INLINE_CODE.sub(keep, source)
    text = re.sub(r"!\[[^\]]*\]\([^)]*\)", "", text)
    text = re.sub(r"\[([^\]]*)\](?:\([^)]*\)|\[[^\]]*\])", r"\1", text)
    text = re.sub(r"<[^>]+>", "", text)
    text = re.sub(r"(\*{1,3})(?=\S)(.+?)(?<=\S)\1", r"\2", text)
    text = re.sub(r"(?<![A-Za-z0-9])(_{1,3})(?=\S)(.+?)(?<=\S)\1(?![A-Za-z0-9])", r"\2", text)
    return re.sub(r"\x00(\d+)\x00", lambda match: codes[int(match[1])], text).strip()


def slugify(text: str) -> str:
    """GitHub heading slug: lower case, drop punctuation, spaces to hyphens."""
    kept = [
        character
        for character in text.lower()
        if character in " -_" or unicodedata.category(character)[0] in "LMN"
    ]
    return "".join(kept).replace(" ", "-")


def anchors(text: str) -> set[str]:
    """All fragments that resolve inside one Markdown document."""
    lines, _ = mask_fences(text)
    result: set[str] = set()
    occurrences: dict[str, int] = {}
    content = COMMENT.sub(blank, "\n".join(lines)).split("\n")
    previous = ""
    for line in content:
        heading = None
        match = ATX_HEADING.match(line)
        if match:
            heading = match[1] or ""
        elif SETEXT_UNDERLINE.match(line) and previous.strip() and not re.match(
                r"^\s*([-*+>|#]|\d+[.)])", previous):
            heading = previous.strip()
        if heading is not None:
            base = slugify(heading_text(heading))
            slug = base
            while slug in occurrences:
                occurrences[base] += 1
                slug = f"{base}-{occurrences[base]}"
            occurrences[slug] = 0
            result.add(slug)
        previous = line
    for match in HTML_ID.finditer(INLINE_CODE.sub(blank, "\n".join(content))):
        result.add(match[2])
    return result


def opens_image(line: str, closing: int) -> bool:
    """Whether the bracket closed at ``closing`` was opened by ``![``."""
    depth = 0
    for index in range(closing, -1, -1):
        depth += {"]": 1, "[": -1}.get(line[index], 0)
        if depth == 0:
            return index > 0 and line[index - 1] == "!"
    return False


def targets(text: str):
    """Yield (line, destination, is_image) for every link in a document."""
    lines, _ = mask_fences(text)
    masked = INLINE_CODE.sub(blank, COMMENT.sub(blank, "\n".join(lines)))
    for number, line in enumerate(masked.split("\n"), 1):
        for match in INLINE_TARGET.finditer(line):
            yield number, match[1].strip("<>"), opens_image(line, match.start())
        definition = REFERENCE_DEFINITION.match(line)
        if definition:
            yield number, definition[1].strip("<>"), False
        for match in HTML_TARGET.finditer(line):
            attribute = match[1].lower()
            values = match[3].split(",") if attribute == "srcset" else [match[3]]
            for value in values:
                parts = value.split()
                if parts:
                    yield number, parts[0], attribute != "href"


def is_historical(path: str) -> bool:
    parts = Path(path).parts
    return parts[-1] in HISTORY_FILES or bool(HISTORY_DIRECTORIES.intersection(parts[:-1]))


def check_document(root: Path, path: str, text: str, known: set[str],
                   cache: dict[str, set[str]]) -> list[Finding]:
    findings = []
    _, unclosed = mask_fences(text)
    if unclosed:
        findings.append(Finding(path, unclosed, "code fence is never closed"))
    if not is_historical(path):
        for number, line in enumerate(text.splitlines(), 1):
            if FORMER_REPOSITORY in line.lower():
                findings.append(Finding(path, number, "uses the former repository URL"))

    for number, destination, is_image in targets(text):
        if (not destination or PLACEHOLDER in destination or SCHEME.match(destination)
                or destination.startswith("//")):
            continue
        kind = "image" if is_image else "link"
        location, _, fragment = destination.partition("#")
        location = unquote(location.split("?", 1)[0])
        if location:
            base = root if location.startswith("/") else (root / path).parent
            resolved = os.path.normpath(base / location.lstrip("/"))
            relative = Path(os.path.relpath(resolved, root)).as_posix()
            if relative != "." and relative not in known:
                label = "missing image" if is_image else "broken link"
                findings.append(Finding(path, number, f"{label}: {destination}"))
                continue
        else:
            relative = path
        if fragment and relative.lower().endswith(".md") and relative in known:
            if relative not in cache:
                cache[relative] = anchors(read(root / relative))
            if unquote(fragment) not in cache[relative]:
                findings.append(Finding(path, number, f"bad {kind} anchor: {destination}"))
    return findings


def missing_readmes(files: list[str]) -> list[Finding]:
    """Device packages (manifest) and adapters (main.c) each need a README."""
    present = set(files)
    findings = []
    for name in files:
        parts = name.split("/")
        package = parts[0] == "device-models" and parts[-1] == "device-package.yaml"
        adapter = len(parts) == 3 and parts[0] == "adapters" and parts[2] == "main.c"
        if not (package or adapter):
            continue
        directory = "/".join(parts[:-1])
        if f"{directory}/README.md" not in present:
            kind = "device package" if package else "adapter"
            findings.append(Finding(name, 1, f"{kind} has no README.md"))
    return findings


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8", errors="replace")


def check(root: Path) -> tuple[list[Finding], int]:
    files = repository_files(root)
    known = set(files)
    for name in files:
        parts = name.split("/")
        known.update("/".join(parts[:index]) for index in range(1, len(parts)))
    documents = [name for name in files
                 if name.lower().endswith(".md") and (root / name).is_file()]
    cache: dict[str, set[str]] = {}
    findings = missing_readmes(files)
    for name in documents:
        findings.extend(check_document(root, name, read(root / name), known, cache))
    return sorted(findings), len(documents)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[2],
                        help="repository root (default: the repository of this script)")
    root = parser.parse_args(argv).root.resolve()
    if not root.is_dir():
        print(f"check_docs: {root} is not a directory", file=sys.stderr)
        return 2
    try:
        findings, count = check(root)
    except (OSError, subprocess.CalledProcessError) as error:
        print(f"check_docs: {error}", file=sys.stderr)
        return 2
    for finding in findings:
        print(finding)
    print(f"check_docs: {count} Markdown files, {len(findings)} findings", file=sys.stderr)
    return 1 if findings else 0


if __name__ == "__main__":
    sys.exit(main())
