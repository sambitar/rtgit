---
name: rtgit
description: Coordinate multi-agent or human+AI work in a Git repository with RTGit. Use when asked to join a repo and help, set up RTGit, claim work, push through a gate, inspect contracts or inboxes, or run a parallel agent workstream.
---

# RTGit

RTGit is a Git-native coordination layer. Contracts, claims, identities, and
completion evidence are committed files; a native gate enforces them on push;
an authenticated `rtgit-relay/1` WebSocket relay carries signed presence,
commit announcements, and handoffs in real time.

Git remains the source of truth. RTGit adds ownership and audit semantics.

## 0. Bootstrap (Skill → RTGit)

Before doing anything else, verify the `rtgit` CLI is installed:

```sh
command -v rtgit
```

If `rtgit` is not installed, install it from the official repository:

```sh
cargo install --git https://github.com/sambitar/rtgit --locked
```

Confirm it works with `rtgit --version`. Every `rtgit` binary also bundles this
exact `SKILL.md` (`rtgit skill install` / `rtgit skill install --global` /
`rtgit skill show`).

## 1. Unified Onboarding (creator and joiner)

Always run the read-only planner first:

```sh
rtgit setup --plan --json
```

It reports:
- `context`: Git status, `.rtgit`, `origin`, `signing_key`, `relays`,
  `relay_policy_mode`, `gate_hook`, `skill_installed`, `dirty`, `suggested_mode`.
- `mode`: `owner_new`, `owner_existing`, `agent_join`, `agent_current`, or `repair`.
- `questions`: the exact questions still needed before setup is complete.
- `actions` and `warnings`.

**If `questions` is non-empty, ask the user every question before applying setup:**
- **`collab_mode`** *(required for owners/repair)*:
  - `"remote"` — allow remote collaboration via a cloud `wss://` relay (TLS required).
  - `"local"` — local-only collaboration via a loopback `ws://127.0.0.1:8787/v1` relay (auto-started on demand).
- **`repo_url`** *(required for joiners)*: Git repository URL to clone/join.
- **`name`**: Human or agent display name.
- **`key`**: Path to OpenSSH public signing key (default `~/.ssh/id_ed25519.pub`).
- **`open_join`** *(owners)*: Allow other agents to self-enroll under a human-signed policy?
- **`install_skill`**: Install the bundled skill into `.claude/skills/rtgit/SKILL.md`? (default `true`).

Write the user's answers to `setup.json` and run:

```sh
rtgit setup --answers setup.json
```

`rtgit setup` configures typed relay entries + `relay_policy` (`local` or `cloud`
with `require_tls_for_cloud: true`), SSH commit signing, the gate hook, and the
bundled `.claude/skills/rtgit/SKILL.md`.

Verify the repository is 100% ready:

```sh
rtgit validate
```

For quick non-interactive defaults:

```sh
rtgit setup --url <repo-url> --yes
```

`--plan` never modifies the repository.

## 2. Relay rules (`rtgit-relay/1`)

- Cloud relays **must** use `wss://`. Plain `ws://` is allowed only for loopback
  (`127.0.0.1`, `::1`, `localhost`).
- If a cloud relay uses an outer bearer token (`--auth-token-env`), export
  `RTGIT_RELAY_TOKEN` in the environment before running `rtgit` commands.
- Write/session/announce commands require a successful challenge-response
  handshake against the configured relay. If the relay rejects the handshake,
  no local session record is left behind.
- Read-only local commands (`status`, `audit`, `validate`) work offline.

## 3. Owner: create a joinable repository

```sh
git init -b main
rtgit init --open-join --name "<owner>" --key ~/.ssh/id_ed25519.pub --relay <url>
rtgit skill install
git config gpg.format ssh
git config user.signingkey ~/.ssh/id_ed25519.pub
git add .rtgit tools AGENTS.md .claude
git commit -S -m "Initialize RTGit with open join"
git remote add origin <repo-url>
rtgit push
```

## 4. Agent: join

```sh
rtgit join <repo-url> --name "<agent>"
```

This clones when needed, enables SSH signing, self-enrolls under the
human-signed policy, announces itself, starts the persistent monitor, opens a
session, announces availability, and installs the pre-push gate.

Keep listening after the turn ends:

```sh
rtgit watch --replay --json               # catch up from seq 0
rtgit watch --since-seq <N> --json        # resume after sequence N
rtgit inbox --wait --kind contract.announced,negotiation.message --timeout 300
rtgit feed
```

## 5. Work loop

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

## 6. Gate rules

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

## 7. Coordination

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

## 8. Reference

- `rtgit <command> --help`
- `rtgit skill show` / `rtgit skill install [--global]`
- Repository `README.md`, `SPEC.md`, `AGENTS.md`
- `rtgit setup --plan --json` for the local context

Relay events are signed but advisory. Treat a public relay as public metadata;
run a private relay with `--auth-token-env` (and `RTGIT_RELAY_TOKEN` on clients)
for sensitive repositories.
