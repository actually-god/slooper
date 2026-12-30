# Changelog fragments

Every PR that users will notice adds one new file here and leaves
`CHANGELOG.md` alone, so two PRs never edit the same lines. Name it after your
branch, with `/` written as `-`: `changelog.d/<branch>.md`.

```markdown
### Added

- **Short bold summary.** What the user can do now, in plain words.

### Fixed

- One bullet per change. Indent the lines
  that continue it by two spaces.
```

Use only these groups, and only the ones you need: `Before you update`,
`Added`, `Changed`, `Removed`, `Fixed`, `Known limitations`.

If your PR makes an entry that is already pending untrue, correct that entry
where it is, here or under `[Unreleased]` in `CHANGELOG.md`. PRs that were
open before this folder existed can keep their `CHANGELOG.md` entry.

Check your file with `python3 scripts/changelog-fold.py --check`.

## Release prep

1. `git fetch --tags`, then `python3 scripts/changelog-fold.py X.Y.Z` with the
   version being cut. It moves every fragment into the pending section of
   `CHANGELOG.md` and deletes the files. Pending entries stay as they are, and
   running it again changes nothing.
2. Edit the section into release voice and rename its heading to
   `## [X.Y.Z] — YYYY-MM-DD`. Commit it together with the deleted fragments.
3. If a fragment lands after that and before the tag, run step 1 again: it goes
   into the `[X.Y.Z]` section. `release.yml` publishes only the top section, so
   no fragment may be left when you tag.
