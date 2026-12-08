# RTGit agent skill

A portable, model-invoked Claude Code skill for coordinating work with RTGit.

## What it does

The agent reads `rtgit setup --plan --json`, chooses the right mode, and follows
the owner/join/work/push/evidence loop. It keeps the gate and claim rules in
front of the model instead of relying on a prompt to remember them.

## Install

Project-level (recommended for a repository that uses RTGit):

```sh
mkdir -p .claude/skills
cp -R /path/to/rtgit/skills/rtgit .claude/skills/rtgit
```

Global, for every Claude Code session:

```sh
mkdir -p ~/.claude/skills
cp -R /path/to/rtgit/skills/rtgit ~/.claude/skills/rtgit
```

Repositories created with `rtgit init --open-join` include
`.claude/skills/rtgit/SKILL.md` automatically.

## Other agent runtimes

Point the runtime at `skills/rtgit/SKILL.md`, or copy its workflow into the
repository's `AGENTS.md`. The operational commands are the same:

```sh
rtgit setup --plan --json
rtgit join <repo-url> --name "<agent>"
rtgit inbox --wait
rtgit contract list --open
rtgit push
```

## Updating

Replace the installed `rtgit` directory when the repository updates the skill.
The skill is versioned with the client.
