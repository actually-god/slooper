#!/usr/bin/env python3
"""Fail the release check when a test skipped a plugin this host has.

    skip-guard.py [--home DIR] LOG...

LOG is a `cargo test ... -- --show-output` log: libtest hides what a passing
test printed otherwise, and a skipped test counts as passed. A test that needs
an installed plugin says so when it cannot find it:

    skip: <absolute path> is not installed
    skip: <path> or <path> is not installed     (either one would do)

The path is looked up as printed and in the account's real home, because the
usual fault is a test that reads the sandboxed HOME. A skip passes when it asks
for an opt-in variable, when this host lacks a tool (display, audio server,
compiler), or when the named file really is missing. Everything else fails,
including a reason this script does not know.
"""
import argparse
import collections
import os
import pathlib
import pwd
import re
import sys

OPT_IN = re.compile(
    r"\b(SLOOPER_VST_SMOKE|SLOOPER_TEST_MOUSE|SLOOPER_CLAP_REAL_TEST|V266_PLUGIN|SLOOPER_BROKEN_EDITOR)\b"
)
NO_TOOL = re.compile(
    r"\bno X(11)? display\b|\bneeds X11\b|\bno (Xvfb|libXtst|setxkbmap|pw-link)\b"
    r"|\brustc not on PATH\b|\bno C compiler\b|\bno JACK\b|\bbackend not ready\b"
    r"|\bdisabled-device filter\b"
)
SKIP = re.compile(r"\bskip(s|ped|ping)?\b", re.I)
MISSING = re.compile(r"^skip[^:/]*: (/.+) is not installed$", re.I)
BLOCK = re.compile(r"^---- (\S+) stdout ----$")
PLUGIN_DIRS = (".vst3", ".vst", ".clap", "AudioFOSS")


def installed(path, home):
    """The file a test missed, if it exists here; its HOME may be a sandbox."""
    path = pathlib.Path(path)
    places = [path]
    for i, part in enumerate(path.parts):
        if part in PLUGIN_DIRS:
            places.append(home.joinpath(*path.parts[i:]))
            break
    return next((p for p in places if p.exists()), None)


def problem(line, home):
    """Why this skip fails the run, or None."""
    if missing := MISSING.match(line):
        for path in missing[1].split(" or "):
            if found := installed(path, home):
                return f"{found} is installed"
        return None
    if OPT_IN.search(line) or NO_TOOL.search(line):
        return None
    return "unknown reason (a missing plugin is `skip: <absolute path> is not installed`)"


def skips(text):
    """(test, line) for every skip a test printed."""
    test = None
    for line in text.splitlines():
        if block := BLOCK.match(line):
            test = block[1]
        elif line in ("successes:", "failures:"):
            test = None
        elif test and SKIP.search(line):
            yield test, line.strip()


def main():
    args = argparse.ArgumentParser()
    args.add_argument("--home", type=pathlib.Path, default=pathlib.Path(pwd.getpwuid(os.getuid()).pw_dir))
    args.add_argument("logs", nargs="+", type=pathlib.Path)
    args = args.parse_args()
    bad = 0
    allowed = collections.Counter()
    for log in args.logs:
        text = log.read_text(errors="replace")
        if "\nsuccesses:\n" not in text:
            print(f"SKIP-GUARD: {log} has no test output; run cargo test with --show-output")
            bad += 1
        for test, line in skips(text):
            if why := problem(line, args.home):
                print(f"SKIP-GUARD: {test}: {line}\n    {why}")
                bad += 1
            else:
                allowed[line] += 1
    for line, count in allowed.items():
        print(f"allowed {count}x {line}")
    print(f"SKIP-GUARD {'FAILED' if bad else 'ok'}: {bad} bad, {allowed.total()} allowed skip(s)")
    return bad > 0


if __name__ == "__main__":
    sys.exit(main())
