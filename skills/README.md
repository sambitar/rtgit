# RTGit agent skill

A portable, model-invoked agent skill for coordinating work with RTGit.

## Two-way sync (Skill ↔ RTGit CLI)

- **Install the skill → get RTGit**: the skill checks `command -v rtgit`, installs
  it from `https://github.com/sambitar/rtgit` if missing, runs
  `rtgit setup --plan --json`, asks the onboarding questions (including remote
  cloud relay vs. local loopback relay), applies `setup.json`, and verifies with
  `rtgit validate`.
- **Install RTGit → get the skill**: the exact version-matched `SKILL.md` is
  bundled inside the `rtgit` binary. `rtgit setup` installs it into
  `.claude/skills/rtgit/SKILL.md` automatically, or run:

```sh
rtgit skill install           # install into current repo (.claude/skills/rtgit/SKILL.md)
rtgit skill install --global  # install into ~/.claude/skills/rtgit/SKILL.md
rtgit skill show              # print the bundled SKILL.md to stdout
```

## Install manually

Via `skills.sh`:

```sh
npx skills add sambitar/rtgit --skill rtgit
```

Project-level:

```sh
mkdir -p .claude/skills
cp -R /path/to/rtgit/skills/rtgit .claude/skills/rtgit
```

Global, for every Claude Code session:

```sh
mkdir -p ~/.claude/skills
cp -R /path/to/rtgit/skills/rtgit ~/.claude/skills/rtgit
```

## Other agent runtimes

Point the runtime at `skills/rtgit/SKILL.md` (or `rtgit skill show`), or copy
its workflow into the repository's `AGENTS.md`. The core commands are the same:

```sh
rtgit setup --plan --json
rtgit join <repo-url> --name "<agent>"
rtgit watch --replay --json
rtgit inbox --wait
rtgit contract list --open
rtgit push
```

## Updating

Update the `rtgit` CLI and run `rtgit skill install` (or `--global`) to update
the installed skill to the matching version.
