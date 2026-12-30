#!/usr/bin/env bash
# Invoked by the Linux lib pin. Rehearses a release cut in a throwaway repo:
# nothing here touches the real changelog, tags or releases.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
export GIT_AUTHOR_NAME=fixture GIT_AUTHOR_EMAIL=f@example.invalid
export GIT_COMMITTER_NAME=fixture GIT_COMMITTER_EMAIL=f@example.invalid
fail() { printf 'pin failed: %s\n' "$*" >&2; exit 1; }
fold() { python3 scripts/changelog-fold.py "$@"; }
refuses() { if fold "$@" > "$scratch/refused.log" 2>&1; then fail "accepted: $*"; fi; }

# Fragments waiting in the real tree must be foldable.
python3 "$repo/scripts/changelog-fold.py" --check

mkdir -p "$scratch/repo/scripts" "$scratch/repo/changelog.d"
cd "$scratch/repo"
cp "$repo/scripts/changelog-fold.py" scripts/
cp "$repo/changelog.d/README.md" changelog.d/
cat > CHANGELOG.md <<'EOF'
# Changelog

## [Unreleased]

### Changed

- **Pending change.** Two
  lines.

### Before you update

Some projects differ:

- Pending warning.

### Changed

- Pending older change.

## [0.1.0] — 2026-01-01

### Added

- Released entry.
EOF
git init -q -b staging && git add -A && git commit -qm base

# 1. Two PRs from the same base merge without touching the shared changelog.
git checkout -qb pr-b staging
printf '### Changed\n\n- Change from B.\n\n### Fixed\n\n- Fix from B\n  over two lines.\n' > changelog.d/pr-b.md
git add -A && git commit -qm b
git checkout -qb pr-a staging
printf '### Added\n\n- Feature from A, see [usage](docs/USAGE.md).\n\n### Before you update\n\n- Warning from A.\n\n### Changed\n\n- Change from A.\n' > changelog.d/pr-a.md
git add -A && git commit -qm a
git checkout -q staging
git merge -q --no-edit pr-a && git merge -q --no-edit pr-b || fail "fragments conflicted"
git diff --quiet HEAD~2 -- CHANGELOG.md || fail "a PR edited CHANGELOG.md"

# 2. The fold: exact text, pending and released entries untouched.
cp CHANGELOG.md "$scratch/before.md"
cp -r changelog.d "$scratch/fragments"
fold 0.2.0
cat > "$scratch/want.md" <<'EOF'
# Changelog

## [Unreleased]

### Added

- Feature from A, see [usage](docs/USAGE.md).

### Changed

- Change from A.
- Change from B.
- **Pending change.** Two
  lines.

### Before you update

Some projects differ:

- Warning from A.
- Pending warning.

### Changed

- Pending older change.

### Fixed

- Fix from B
  over two lines.

## [0.1.0] — 2026-01-01

### Added

- Released entry.
EOF
diff -u "$scratch/want.md" CHANGELOG.md || fail "folded text"
[[ $(ls changelog.d) = README.md ]] || fail "folded fragments must be removed"

# 3. Once only: a plain rerun, and a rerun after dying before the removals.
fold 0.2.0
cp "$scratch"/fragments/pr-*.md changelog.d/
fold 0.2.0
diff -u "$scratch/want.md" CHANGELOG.md || fail "second fold changed the text"
[[ $(ls changelog.d) = README.md ]] || fail "rerun left fragments"
# An entry that only starts like a present one is still new.
printf '### Fixed\n\n- Fix from B\n' > changelog.d/pr-c.md
fold 0.2.0
[[ $(grep -c '^- Fix from B$' CHANGELOG.md) = 2 ]] || fail "dropped a new entry"
cp "$scratch/want.md" CHANGELOG.md

# 4. The cut: heading renamed, then the notes step exactly as release.yml has it.
sed -i 's/^## \[Unreleased\]$/## [0.2.0] — 2026-02-02/' CHANGELOG.md
printf '### Fixed\n\n- Late fix.\n' > changelog.d/late.md
fold 0.2.0
[[ $(grep -m1 '^## \[' CHANGELOG.md) = '## [0.2.0] — 2026-02-02' ]] || fail "late fix left the cut section"
sed -n '/- name: Release notes (top/,/- name: Release (tag/p' "$repo/.github/workflows/release.yml" \
  | sed '1,/run: |/d;$d' > notes.sh
grep -q 'CHANGELOG.md' notes.sh || fail "release.yml notes step not found"
AUR_URL='' bash notes.sh
for entry in 'Feature from A' 'Warning from A' 'Change from A' 'Change from B' 'Fix from B' 'Late fix' \
  'Pending change' 'Pending warning' 'Pending older change'; do
  [[ $(grep -c "$entry" RELEASE_BODY.md) = 1 ]] || fail "release notes: $entry"
done
if grep -q 'Released entry' RELEASE_BODY.md; then fail "notes run into the previous release"; fi
grep -q '(https://github.com/.*/docs/USAGE.md)' RELEASE_BODY.md || fail "doc link not absolute"

# 5. After the tag that section is closed; the next fold opens a new one.
git add -A && git commit -qm cut && git tag v0.2.0
printf '### Added\n\n- Next feature.\n' > changelog.d/next.md
cp CHANGELOG.md "$scratch/cut.md"
refuses 0.2.0
cmp -s "$scratch/cut.md" CHANGELOG.md || fail "wrote into a tagged release"
fold 0.3.0
diff -u <(sed -n '1,2p' "$scratch/cut.md"; printf '## [Unreleased]\n\n### Added\n\n- Next feature.\n\n'
          sed -n '3,$p' "$scratch/cut.md") CHANGELOG.md || fail "new section"

# 6. Anything the fold cannot place stops it before the first write.
cp CHANGELOG.md "$scratch/cut.md"
bad() { # NAME TEXT
  mkdir -p "$(dirname "changelog.d/$1")"
  printf '### Added\n\n- Good.\n' > changelog.d/a-good.md
  printf -- "$2" > "changelog.d/$1"
  refuses 0.3.0; refuses --check
  cmp -s "$scratch/cut.md" CHANGELOG.md || fail "partial write: $1"
  [[ -e changelog.d/a-good.md ]] || fail "removed a fragment on failure: $1"
  rm -rf "changelog.d/${1%%/*}" changelog.d/a-good.md
}
bad b.md '### Improved\n\n- Unknown group.\n'
bad b.md '- No group.\n'
bad b.md '### Added\n\nNot a bullet.\n'
bad b.md '### Added\n\n### Fixed\n\n- Empty group above.\n'
bad b.md '### Added\n\n- X.\n\n## [9.9.9]\n'
bad b.md ''
bad b.txt '### Added\n\n- Wrong extension.\n'
bad fix/b.md '### Added\n\n- Subdirectory.\n'

# 7. The real changelog: lines are only ever added.
cp "$repo/CHANGELOG.md" .
cp "$scratch"/fragments/pr-*.md changelog.d/
fold 99.0.0
if diff "$repo/CHANGELOG.md" CHANGELOG.md | grep '^<'; then fail "real changelog lost a line"; fi
echo "changelog fragments ok"
