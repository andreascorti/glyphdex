#!/usr/bin/env python3
"""Release version helper used by .github/workflows/release-macos.yml.

  release-version.py next [auto|patch|minor|major]   print the next version
  release-version.py set <version>                   write it to Cargo.toml and Cargo.lock
  release-version.py notes                           print the commit subjects since the latest v* tag

`next` starts from the latest v* tag and reads the conventional commits since it:
a breaking change bumps minor (major from 1.0.0), feat bumps minor, anything else
bumps patch. With no tag yet, the version in Cargo.toml is the starting point.
If Cargo.toml is already ahead of the latest tag (a release that failed after the
bump), that version is used as is.
"""
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SEMVER = re.compile(r"^(\d+)\.(\d+)\.(\d+)$")


def parse(version):
    match = SEMVER.match(version)
    if not match:
        sys.exit(f"Unsupported version '{version}' (expected MAJOR.MINOR.PATCH)")
    return tuple(int(part) for part in match.groups())


def git(*args):
    return subprocess.run(
        ["git", *args], cwd=ROOT, check=True, capture_output=True, text=True
    ).stdout.strip()


def cargo_version():
    with open(ROOT / "Cargo.toml", "rb") as fh:
        return tomllib.load(fh)["workspace"]["package"]["version"]


def latest_tag():
    tags = [t for t in git("tag", "--list", "v*").splitlines() if SEMVER.match(t[1:])]
    return max(tags, key=lambda t: parse(t[1:])) if tags else None


def detect_bump(tag):
    rev = f"{tag}..HEAD" if tag else "HEAD"
    raw = git("log", rev, "--format=%s%n%b%x1e")
    level = None
    for entry in filter(str.strip, raw.split("\x1e")):
        subject = entry.strip().splitlines()[0]
        if subject.startswith("chore(release)"):
            continue
        if re.match(r"^\w+(\([^)]*\))?!:", subject) or "BREAKING CHANGE" in entry:
            return "breaking"
        level = "feat" if subject.startswith("feat") else level or "other"
    return level


def next_version(mode):
    tag = latest_tag()
    current = cargo_version()
    if tag and parse(current) > parse(tag[1:]):
        return current
    base = parse(tag[1:] if tag else current)
    if mode == "auto":
        change = detect_bump(tag)
        if tag and change is None:
            sys.exit(f"Nothing to release since {tag}")
        if not tag:
            return current
        if change == "breaking":
            mode = "major" if base[0] >= 1 else "minor"
        else:
            mode = "minor" if change == "feat" else "patch"
    major, minor, patch = base
    if mode == "major":
        return f"{major + 1}.0.0"
    if mode == "minor":
        return f"{major}.{minor + 1}.0"
    return f"{major}.{minor}.{patch + 1}"


def set_version(new):
    parse(new)
    old = cargo_version()
    toml_path = ROOT / "Cargo.toml"
    text = toml_path.read_text()
    text, count = re.subn(
        r'(\[workspace\.package\][^\[]*?\nversion\s*=\s*)"[^"]+"',
        rf'\g<1>"{new}"',
        text,
        count=1,
    )
    if count != 1:
        sys.exit("Could not find [workspace.package] version in Cargo.toml")
    toml_path.write_text(text)
    lock_path = ROOT / "Cargo.lock"
    if lock_path.exists():
        lock = re.sub(
            rf'(name = "glyphdex[^"]*"\nversion = ")({re.escape(old)})"',
            rf'\g<1>{new}"',
            lock_path.read_text(),
        )
        lock_path.write_text(lock)


def notes():
    """One bullet per commit subject since the latest tag, for the update manifest."""
    tag = latest_tag()
    rev = f"{tag}..HEAD" if tag else "HEAD"
    subjects = git("log", rev, "--no-merges", "--format=%s").splitlines()
    return "\n".join(f"- {s}" for s in subjects if s and not s.startswith("chore(release)"))


def main():
    args = sys.argv[1:]
    if args[:1] == ["next"]:
        mode = args[1] if len(args) > 1 else "auto"
        if mode not in ("auto", "patch", "minor", "major"):
            sys.exit(f"Unknown bump '{mode}'")
        print(next_version(mode))
    elif args[:1] == ["notes"]:
        print(notes())
    elif args[:1] == ["set"] and len(args) == 2:
        set_version(args[1])
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
