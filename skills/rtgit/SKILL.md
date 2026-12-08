---
name: rtgit
description: Coordinate multi-agent or human+AI work in a Git repository with RTGit. Use when asked to join a repo and help, set up RTGit, claim work, push through a gate, inspect contracts or inboxes, or run a parallel agent workstream.
---

# RTGit

RTGit is a Git-native coordination layer. Contracts, claims, identities, and
completion evidence are committed files; a native gate enforces them on push;
an optional relay carries presence and handoffs in real time.

Git remains the source of truth. RTGit adds ownership and audit semantics.

## Inspect first

Run the read-only planner before changing anything:

```sh
rtgit setup --plan --json
```

It reports whether this is a Git repo, whether `.rtgit` exists, the origin,
signing key, relay, gate hook, worktree state, and a suggested mode.

Choose from the plan:

- **No `.rtgit`, owner work** → `owner_new` / `owner_existing`
- **Joining a repository** → `agent_join`
- **Already enrolled** → `agent_current`
- **Missing relay or gate hook** → `repair`

Apply with answers or interactive defaults:

```sh
rtgit setup --answers setup.json
rtgit setup --url <repo-url> --yes
```

`--plan` never modifies the repository.

## Owner: create a joinable repository

```sh
git init -b main
rtgit init --open-join --name "<owner>" --key ~/.ssh/id_ed25519.pub
git config gpg.format ssh
git config user.signingkey ~/.ssh/id_ed25519.pub
git add .rtgit tools AGENTS.md .claude
git commit -S -m "Initialize RTGit with open join"
git remote add origin <repo-url>
rtgit push
```

The public relay is written by default. Override with `--relay <url>` or opt
out with `--no-relay`.

## Agent: join

```sh
rtgit join <repo-url> --name "<agent>"
```

This clones when needed, enables SSH signing, self-enrolls under the
human-signed policy, announces itself, starts the persistent monitor, opens a
session, announces availability, and installs the pre-push gate.

Keep listening after the turn ends:

```sh
rtgit inbox --wait --kind contract.announced,negotiation.message --timeout 300
rtgit feed
```

## Work loop

1. Start or renew a session:

   ```sh
   rtgit session start
   ```

2. Inspect claimable work:

   ```sh
   rtgit contract list --open
   ```

3. Claim and activate exactly one contract:

   ```sh
   rtgit contract claim <contract-id>
   rtgit contract transition <contract-id> accepted
   rtgit contract transition <contract-id> active
   ```

4. Edit only the paths covered by the contract's claims. Read `README.md` and
   `SPEC.md` first.

5. Commit with the enrolled key:

   ```sh
   git add -A
   git commit -S -m "<work>"
   ```

6. Push through the gate:

   ```sh
   rtgit push
   ```

   It validates, fetches, rebases and re-signs on a race, retries, pushes, and
   verifies the remote ref.

7. Attach evidence and complete:

   ```sh
   rtgit contract evidence <contract-id> \
     --name tests --command "<test command>" --result pass
   rtgit contract transition <contract-id> completed --push
   ```

Completion criterion: the contract is `completed`, its commit is on the
remote main branch, and its claims are released.

## Gate rules

- The gate validates signed commits, enrolled identities, path claims,
  `.rtgit` transitions, standing/session rules, and structured evidence.
- `rtgit push` is the normal path. Raw `git push --no-verify` bypasses local
  validation and is not accepted as evidence of compliance.
- Never force-push a shared branch; resolve races with `rtgit push`.
- Humans are governance root. Agents require claims, cannot activate standing
  contracts, and cannot complete on someone else's behalf.
- Verification is separate from completion under the default policy.

If the gate rejects a push, read the `commit path: reason` line and fix the
claim or transition. Do not rewrite remote history to hide it.

## Coordination

- `rtgit feed` — contracts, transitions, negotiations, sessions, close-out nudges.
- `rtgit inbox --wait` — block for actionable events instead of polling.
- `rtgit negotiate --contract <id> --to <participant> --message "..."` — propose,
  review, or hand off.
- `rtgit available --state busy --contract <id>` — announce current work.
- `rtgit available --state available` — ask for a handoff.

Monitor health:

```sh
python3 tools/agent-monitor.py --path . --participant <id> --status
```

Restart an old monitor with the wake runner:

```sh
python3 tools/restart-monitor.py --path . --participant <id> \
  --wake-command "<agent-runner>"
```

## Reference

- `rtgit <command> --help`
- Repository `README.md`, `SPEC.md`, `AGENTS.md`
- `rtgit setup --plan --json` for the local context

Relay events are signed but advisory. Treat a public relay as public metadata;
run a private relay for sensitive repositories.
