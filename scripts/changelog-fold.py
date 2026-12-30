#!/usr/bin/env python3
"""Fold changelog.d/*.md into the pending section of CHANGELOG.md.

changelog-fold.py X.Y.Z    release prep: fold, then delete the fragments
changelog-fold.py --check  validate the fragments, change nothing

The format and the release steps are in changelog.d/README.md.
"""
import argparse
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CHANGELOG = ROOT / "CHANGELOG.md"
FRAGMENTS = ROOT / "changelog.d"
# In the order a section lists them.
GROUPS = ["Before you update", "Added", "Changed", "Removed", "Fixed", "Known limitations"]
GROUP_HEADING = re.compile(r"^### (.+)\n", re.M)


def parse(path):
    """[(group, bullets)] of one fragment; exits on anything the fold could not place."""
    name = path.relative_to(ROOT)
    if path.suffix != ".md" or not path.is_file():
        sys.exit(f"{name}: expected changelog.d/<branch>.md, with '/' in the branch written as '-'")
    lead, *parts = GROUP_HEADING.split(path.read_text(encoding="utf-8").rstrip() + "\n")
    if lead.strip() or not parts:
        sys.exit(f"{name}: must start with a '### <group>' heading")
    entries = []
    for group, body in zip(parts[::2], parts[1::2]):
        body = body.strip("\n")
        if group not in GROUPS:
            sys.exit(f"{name}: unknown group '{group}'; use one of: {', '.join(GROUPS)}")
        if not body.startswith("- "):
            sys.exit(f"{name}: '{group}' must hold '- ' bullets")
        for line in body.split("\n"):
            if line.strip() and not line.startswith(("- ", "  ")):
                sys.exit(f"{name}: not a bullet or an indented continuation: {line}")
        entries.append((group, body))
    return entries


def insert(section, group, body):
    """`section` with `body` on top of the first `group`, which is created if missing."""
    # Already there: an earlier run stopped before it deleted the fragment.
    if re.search(rf"^{re.escape(body)}$(?!\n[ \t])", section, re.M):
        return section
    headings = list(GROUP_HEADING.finditer(section))
    for i, h in enumerate(headings):
        if h[1] == group:
            end = headings[i + 1].start() if i + 1 < len(headings) else len(section)
            # A group can open with a paragraph; its bullets start below that.
            bullet = re.compile(r"^- ", re.M).search(section, h.end(), end)
            if bullet:
                return section[:bullet.start()] + body + "\n" + section[bullet.start():]
            return section[:end].rstrip("\n") + f"\n\n{body}\n\n" + section[end:]
    later = GROUPS[GROUPS.index(group) + 1:]
    at = next((h.start() for h in headings if h[1] in later), len(section))
    return section[:at].rstrip("\n") + f"\n\n### {group}\n\n{body}\n\n" + section[at:]


def fold(text, version, entries):
    sections = list(re.finditer(r"^## \[([^\]]+)\].*\n", text, re.M))
    if not sections:
        sys.exit("CHANGELOG.md has no '## [' section")
    if sections[0][1] in ("Unreleased", version):
        start = sections[0].start()
        end = sections[1].start() if len(sections) > 1 else len(text)
        section = text[start:end]
    else:
        start = end = sections[0].start()
        section = "## [Unreleased]\n\n"
    # Each entry goes on top of its group, so the last one inserted comes first.
    for group, body in reversed(entries):
        section = insert(section, group, body)
    return text[:start] + section + text[end:]


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument("version", nargs="?", help="version being cut, for example 0.26.0")
    args.add_argument("--check", action="store_true", help="validate the fragments, change nothing")
    opts = args.parse_args()
    if opts.check == bool(opts.version):
        args.error("give either the version being cut or --check")
    if opts.version and not re.fullmatch(r"\d+\.\d+\.\d+", opts.version):
        args.error("the version is X.Y.Z, without a 'v'")

    paths = sorted(p for p in FRAGMENTS.iterdir() if p.name != "README.md")
    entries = [entry for path in paths for entry in parse(path)]
    if opts.check:
        print(f"{len(paths)} changelog fragment(s) ok")
        return
    tag = f"v{opts.version}"
    if subprocess.run(["git", "tag", "-l", tag], cwd=ROOT, check=True, capture_output=True, text=True).stdout.strip():
        sys.exit(f"{tag} is already tagged; give the next version")
    if not paths:
        print("no changelog fragments to fold")
        return
    text = fold(CHANGELOG.read_text(encoding="utf-8"), opts.version, entries)
    # Replace the changelog in one step, and only then delete: a run that dies
    # in between is finished by the next one.
    tmp = CHANGELOG.with_name("CHANGELOG.md.tmp")
    tmp.write_text(text, encoding="utf-8", newline="\n")
    os.replace(tmp, CHANGELOG)
    for path in paths:
        path.unlink()
    print(f"folded {len(paths)} changelog fragment(s)")


if __name__ == "__main__":
    main()
